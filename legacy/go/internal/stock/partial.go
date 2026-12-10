// Package stock contains database-independent inventory arithmetic.
package stock

import (
	"errors"
	"fmt"
	"math"
	"math/big"
	"regexp"
	"strconv"
	"strings"
)

// Decimal is immutable; its zero value is zero. Decimal input is not rounded
// through binary floating point when calculating balances.
type Decimal struct{ r *big.Rat }

var decimalPattern = regexp.MustCompile("^[+-]?[0-9]+([.][0-9]+)?$")

func ParseDecimal(raw string) (Decimal, error) {
	raw = strings.NewReplacer(" ", "", "\u00a0", "", ",", ".").Replace(strings.TrimSpace(raw))
	if len(raw) > 1000 || !decimalPattern.MatchString(raw) {
		return Decimal{}, fmt.Errorf("invalid decimal: %q", raw)
	}
	r, ok := new(big.Rat).SetString(raw)
	if !ok {
		return Decimal{}, errors.New("invalid decimal")
	}
	return Decimal{r}, nil
}
func Int(n int64) Decimal { return Decimal{new(big.Rat).SetInt64(n)} }
func FromFloat(n float64) (Decimal, error) {
	if math.IsInf(n, 0) || math.IsNaN(n) {
		return Decimal{}, errors.New("nonfinite decimal")
	}
	return ParseDecimal(strconv.FormatFloat(n, 'f', -1, 64))
}
func (d Decimal) rat() *big.Rat {
	if d.r == nil {
		return new(big.Rat)
	}
	return d.r
}
func (d Decimal) Cmp(x Decimal) int      { return d.rat().Cmp(x.rat()) }
func (d Decimal) Add(x Decimal) Decimal  { return Decimal{new(big.Rat).Add(d.rat(), x.rat())} }
func (d Decimal) Sub(x Decimal) Decimal  { return Decimal{new(big.Rat).Sub(d.rat(), x.rat())} }
func (d Decimal) MulInt(x int64) Decimal { return Decimal{new(big.Rat).Mul(d.rat(), Int(x).rat())} }
func (d Decimal) Float64() (float64, error) {
	v, _ := d.rat().Float64()
	if math.IsInf(v, 0) || math.IsNaN(v) {
		return 0, errors.New("decimal exceeds database numeric range")
	}
	return v, nil
}

// String returns an exact finite decimal for decimal inputs and their sums
// and products. Division is only used internally for counting pieces.
func (d Decimal) String() string {
	r := d.rat()
	den := new(big.Int).Set(r.Denom())
	two, five := big.NewInt(2), big.NewInt(5)
	a, b := 0, 0
	for new(big.Int).Mod(den, two).Sign() == 0 {
		den.Quo(den, two)
		a++
	}
	for new(big.Int).Mod(den, five).Sign() == 0 {
		den.Quo(den, five)
		b++
	}
	if den.Cmp(big.NewInt(1)) != 0 {
		return r.RatString()
	}
	n := max(a, b)
	s := r.FloatString(n)
	if n > 0 {
		s = strings.TrimRight(strings.TrimRight(s, "0"), ".")
	}
	return s
}
func (d Decimal) MarshalJSON() ([]byte, error) { return []byte(d.String()), nil }
func nonnegative(d Decimal) Decimal {
	if d.Cmp(Decimal{}) < 0 {
		return Decimal{}
	}
	return d
}
func minDecimal(a, b Decimal) Decimal {
	if a.Cmp(b) > 0 {
		return b
	}
	return a
}

var (
	ErrInvalidAmount   = errors.New("amount must be positive")
	ErrInsufficient    = errors.New("insufficient property stock")
	ErrInvalidNorm     = errors.New("consumable property must have a positive norm")
	ErrUnrepresentable = errors.New("stock cannot be represented by legacy quantity and single remainder")
)

type PartialSetting struct {
	PropertyID int64
	Norm       Decimal
	Remaining  *Decimal
	FullReason bool
}
type PartialState struct {
	Quantity  int64
	Remaining map[int64]Decimal
	Emptied   bool
}

func Total(quantity int64, norm, remaining Decimal) Decimal {
	if quantity <= 0 {
		return Decimal{}
	}
	return norm.MulInt(quantity - 1).Add(nonnegative(remaining))
}
func PiecesInStock(total, norm Decimal) (int64, error) {
	if norm.Cmp(Decimal{}) <= 0 {
		return 0, ErrInvalidNorm
	}
	if total.Cmp(Decimal{}) <= 0 {
		return 0, nil
	}
	r := new(big.Rat).Quo(total.rat(), norm.rat())
	q, rem := new(big.Int), new(big.Int)
	q.QuoRem(r.Num(), r.Denom(), rem)
	if rem.Sign() > 0 {
		q.Add(q, big.NewInt(1))
	}
	if !q.IsInt64() {
		return 0, errors.New("piece count overflow")
	}
	return q.Int64(), nil
}

// ApplyPartial calculates a signed movement on an immutable snapshot. The
// legacy data model derives a common piece count from the maximum count held
// by any full-reason property. If distinct property balances cannot be
// represented by a common count plus a bounded remainder, reject rather than
// silently discard or invent stock. Ordinary representable cases match PHP.
func ApplyPartial(quantity int64, settings []PartialSetting, propertyID int64, amount Decimal, writeoff bool) (PartialState, error) {
	return ApplyPartialBatch(quantity, settings, map[int64]Decimal{propertyID: amount}, writeoff)
}

// ApplyPartialBatch validates the final combined balance, not an intermediate
// balance that need not be representable while several properties change.
func ApplyPartialBatch(quantity int64, settings []PartialSetting, amounts map[int64]Decimal, writeoff bool) (PartialState, error) {
	signed := map[int64]Decimal{}
	for id, amount := range amounts {
		if amount.Cmp(Decimal{}) <= 0 {
			return PartialState{}, ErrInvalidAmount
		}
		if writeoff {
			amount = Decimal{}.Sub(amount)
		}
		signed[id] = amount
	}
	return ApplySignedPartialBatch(quantity, settings, signed)
}

// Signed changes support correcting several actual balances at once.
func ApplySignedPartialBatch(quantity int64, settings []PartialSetting, amounts map[int64]Decimal) (PartialState, error) {
	out := PartialState{}
	if len(amounts) == 0 {
		return out, ErrInvalidAmount
	}
	if quantity < 0 {
		return out, errors.New("negative quantity")
	}
	norms := map[int64]Decimal{}
	balances := map[int64]Decimal{}
	for _, s := range settings {
		if s.Norm.Cmp(Decimal{}) <= 0 {
			return out, ErrInvalidNorm
		}
		if _, exists := norms[s.PropertyID]; exists {
			return out, errors.New("duplicate property setting")
		}
		norms[s.PropertyID] = s.Norm
		remaining := s.Norm
		if s.Remaining != nil {
			remaining = *s.Remaining
		}
		if remaining.Cmp(Decimal{}) < 0 || remaining.Cmp(s.Norm) > 0 {
			return out, ErrUnrepresentable
		}
		balances[s.PropertyID] = Total(quantity, s.Norm, remaining)
	}
	for propertyID, amount := range amounts {
		if _, ok := norms[propertyID]; !ok {
			return out, ErrInvalidNorm
		}
		balances[propertyID] = balances[propertyID].Add(amount)
		if balances[propertyID].Cmp(Decimal{}) < 0 {
			return out, ErrInsufficient
		}
	}
	next := int64(0)
	reasons := 0
	for _, s := range settings {
		if s.FullReason {
			n, err := PiecesInStock(balances[s.PropertyID], s.Norm)
			if err != nil {
				return out, err
			}
			next = max(next, n)
			reasons++
		}
	}
	if reasons == 0 {
		next = quantity
	}
	remaining := map[int64]Decimal{}
	for _, s := range settings {
		balance := balances[s.PropertyID]
		if next == 0 {
			if balance.Cmp(Decimal{}) != 0 {
				return out, ErrUnrepresentable
			}
			remaining[s.PropertyID] = Decimal{}
			continue
		}
		r := balance.Sub(s.Norm.MulInt(next - 1))
		if r.Cmp(Decimal{}) < 0 || r.Cmp(s.Norm) > 0 {
			return out, ErrUnrepresentable
		}
		remaining[s.PropertyID] = r
	}
	return PartialState{Quantity: next, Remaining: remaining, Emptied: next == 0}, nil
}

// ChangeNorm implements the two explicit choices for a single consumable
// property. The caller must validate the resulting common piece count against
// every other property before persistence.
func ChangeNorm(quantity int64, oldNorm, remaining, newNorm Decimal, mode string) (PartialState, error) {
	if quantity < 0 || oldNorm.Cmp(Decimal{}) <= 0 || newNorm.Cmp(Decimal{}) <= 0 {
		return PartialState{}, ErrInvalidNorm
	}
	if remaining.Cmp(Decimal{}) < 0 || remaining.Cmp(oldNorm) > 0 {
		return PartialState{}, ErrUnrepresentable
	}
	switch mode {
	case "recalculate":
		total := Total(quantity, oldNorm, remaining)
		n, err := PiecesInStock(total, newNorm)
		if err != nil {
			return PartialState{}, err
		}
		r := Decimal{}
		if n > 0 {
			r = total.Sub(newNorm.MulInt(n - 1))
		}
		return PartialState{Quantity: n, Remaining: map[int64]Decimal{0: r}, Emptied: n == 0}, nil
	case "keep":
		r := minDecimal(remaining, newNorm)
		if quantity == 0 {
			r = Decimal{}
		}
		return PartialState{Quantity: quantity, Remaining: map[int64]Decimal{0: r}, Emptied: quantity == 0}, nil
	default:
		return PartialState{}, errors.New("explicit norm decision required")
	}
}
