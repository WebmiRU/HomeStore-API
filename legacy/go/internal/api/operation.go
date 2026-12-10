package api

import (
	"encoding/json"
	"errors"
	"fmt"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/stock"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
	"net/http"
	"strings"
	"unicode/utf8"
)

func operationDecimal(v any) (stock.Decimal, bool) {
	var raw string
	switch n := v.(type) {
	case string:
		raw = n
	case json.Number:
		raw = n.String()
	default:
		return stock.Decimal{}, false
	}
	d, err := stock.ParseDecimal(raw)
	return d, err == nil
}
func operationComment(w http.ResponseWriter, b map[string]any) (*string, bool) {
	raw := b["comment"]
	if raw == nil {
		return nil, true
	}
	v, ok := raw.(string)
	if !ok || utf8.RuneCountInString(v) > 1000 {
		dictionaryValidation(w, "comment", "Invalid comment.")
		return nil, false
	}
	v = strings.TrimSpace(v)
	if v == "" {
		return nil, true
	}
	return &v, true
}
func operationHandler(repo store.Repository) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		s, ok := repo.(store.OperationRepository)
		if !ok {
			internalError(w, errors.New("operation repository unavailable"))
			return
		}
		actor := r.Context().Value(ownerKey{}).(int64)
		b, ok := requestMap(w, r)
		if !ok {
			return
		}
		typ, ok := b["type"].(string)
		if !ok || typ != "operation.writeoff" && typ != "operation.replenish" {
			dictionaryValidation(w, "type", "The selected type is invalid.")
			return
		}
		comment, ok := operationComment(w, b)
		if !ok {
			return
		}
		list, ok := b["payload"].([]any)
		if !ok || len(list) == 0 || len(list) > 1000 {
			dictionaryValidation(w, "payload", "The payload field is required and must be an array.")
			return
		}
		input := []store.OperationInput{}
		payload := []map[string]any{}
		for i, raw := range list {
			key := fmt.Sprintf("payload.%d", i)
			m, ok := raw.(map[string]any)
			if !ok {
				dictionaryValidation(w, key, "Invalid row.")
				return
			}
			code, ok := m["code"].(string)
			code = strings.TrimSpace(code)
			if !ok || utf8.RuneCountInString(code) < 8 || utf8.RuneCountInString(code) > 256 {
				dictionaryValidation(w, key+".code", "Invalid code.")
				return
			}
			row := store.OperationInput{Code: code}
			clean := map[string]any{"code": code}
			if raw, exists := m["item_id"]; exists {
				if raw != nil {
					id, ok := intInput(raw)
					if !ok {
						dictionaryValidation(w, key+".item_id", "Invalid item id.")
						return
					}
					row.ItemID = &id
				}
				clean["item_id"] = raw
			}
			if raw, exists := m["quantity"]; exists {
				n, ok := signedIntInput(raw)
				if !ok || n < 1 {
					dictionaryValidation(w, key+".quantity", "The quantity must be at least 1.")
					return
				}
				row.Quantity = n
				clean["quantity"] = raw
			}
			if raw, exists := m["parts"]; exists {
				parts, ok := raw.([]any)
				if !ok || len(parts) == 0 || len(parts) > 20 {
					dictionaryValidation(w, key+".parts", "Invalid parts.")
					return
				}
				cleanParts := []map[string]any{}
				for j, raw := range parts {
					k := fmt.Sprintf("%s.parts.%d", key, j)
					part, ok := raw.(map[string]any)
					if !ok {
						dictionaryValidation(w, k, "Invalid part.")
						return
					}
					id, ok := intInput(part["property_id"])
					if !ok {
						dictionaryValidation(w, k+".property_id", "Invalid property.")
						return
					}
					amount, ok := operationDecimal(part["amount"])
					if !ok || amount.Cmp(stock.Int(0)) <= 0 {
						dictionaryValidation(w, k+".amount", "The amount must be positive.")
						return
					}
					row.Parts = append(row.Parts, store.OperationPart{PropertyID: id, Amount: amount})
					cleanParts = append(cleanParts, map[string]any{"property_id": part["property_id"], "amount": part["amount"]})
				}
				clean["parts"] = cleanParts
			}
			input = append(input, row)
			payload = append(payload, clean)
		}
		out, err := s.ApplyOperation(r.Context(), actor, strings.TrimPrefix(typ, "operation."), comment, input, clientIP(r), r.UserAgent())
		if err != nil {
			var v *store.OperationValidation
			switch {
			case errors.Is(err, store.ErrForbidden):
				jsonResponse(w, 403, map[string]string{"message": "Forbidden"})
			case errors.As(err, &v) || errors.Is(err, store.ErrCodedReplenishment):
				dictionaryValidation(w, "payload", err.Error())
			default:
				internalError(w, err)
			}
			return
		}
		jsonResponse(w, 200, map[string]any{"type": typ, "comment": comment, "operation": out.Operation, "payload": payload, "rows": out.Rows})
	}
}

func reverseOperationHandler(repo store.Repository) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		s, ok := repo.(store.OperationRepository)
		if !ok {
			internalError(w, errors.New("operation repository unavailable"))
			return
		}
		actor := r.Context().Value(ownerKey{}).(int64)
		id, ok := inputID(r, "model")
		if !ok || id <= 0 {
			jsonResponse(w, 404, map[string]string{"message": "Not Found"})
			return
		}
		b, ok := requestMap(w, r)
		if !ok {
			return
		}
		comment, ok := operationComment(w, b)
		if !ok {
			return
		}
		list, ok := b["rows"].([]any)
		if !ok || len(list) == 0 || len(list) > 1000 {
			dictionaryValidation(w, "rows", "The rows field is required.")
			return
		}
		rows := []store.ReverseSelection{}
		for i, raw := range list {
			key := fmt.Sprintf("rows.%d", i)
			m, ok := raw.(map[string]any)
			if !ok {
				dictionaryValidation(w, key, "Invalid row.")
				return
			}
			rowID, ok := intInput(m["row_id"])
			if !ok {
				dictionaryValidation(w, key+".row_id", "Invalid row id.")
				return
			}
			quantity, ok := signedIntInput(m["quantity"])
			if !ok || quantity < 1 {
				dictionaryValidation(w, key+".quantity", "The quantity must be at least 1.")
				return
			}
			s := store.ReverseSelection{RowID: rowID, Quantity: quantity}
			if raw, exists := m["amount"]; exists {
				a, ok := operationDecimal(raw)
				if !ok || a.Cmp(stock.Int(0)) <= 0 {
					dictionaryValidation(w, key+".amount", "The amount must be positive.")
					return
				}
				s.Amount = &a
			}
			rows = append(rows, s)
		}
		out, err := s.ReverseOperation(r.Context(), actor, id, comment, rows)
		if err != nil {
			var v *store.OperationValidation
			switch {
			case errors.Is(err, store.ErrNotFound):
				jsonResponse(w, 404, map[string]string{"message": "No query results for model [App\\Models\\StockOperation] " + r.PathValue("model")})
			case errors.Is(err, store.ErrForbidden):
				jsonResponse(w, 403, map[string]string{"message": "Forbidden"})
			case errors.As(err, &v):
				dictionaryValidation(w, "operation", err.Error())
			default:
				internalError(w, err)
			}
			return
		}
		jsonResponse(w, 201, map[string]any{"data": out})
	}
}

func correctionHandler(repo store.Repository) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		s, ok := repo.(store.OperationRepository)
		if !ok {
			internalError(w, errors.New("operation repository unavailable"))
			return
		}
		actor := r.Context().Value(ownerKey{}).(int64)
		b, ok := requestMap(w, r)
		if !ok {
			return
		}
		comment, ok := operationComment(w, b)
		if !ok {
			return
		}
		list, ok := b["payload"].([]any)
		if !ok || len(list) == 0 || len(list) > 50 {
			dictionaryValidation(w, "payload", "Invalid correction payload.")
			return
		}
		input := []store.CorrectionInput{}
		for i, raw := range list {
			key := fmt.Sprintf("payload.%d", i)
			m, ok := raw.(map[string]any)
			if !ok {
				dictionaryValidation(w, key, "Invalid row.")
				return
			}
			id, ok := intInput(m["item_id"])
			if !ok {
				dictionaryValidation(w, key+".item_id", "Invalid item id.")
				return
			}
			row := store.CorrectionInput{ItemID: id}
			if raw, exists := m["quantity"]; exists {
				n, ok := signedIntInput(raw)
				if !ok || n < 0 {
					dictionaryValidation(w, key+".quantity", "Invalid quantity.")
					return
				}
				row.Quantity = &n
			}
			if raw, exists := m["properties"]; exists {
				parts, ok := raw.([]any)
				if !ok || len(parts) > 100 {
					dictionaryValidation(w, key+".properties", "Invalid properties.")
					return
				}
				for j, raw := range parts {
					k := fmt.Sprintf("%s.properties.%d", key, j)
					p, ok := raw.(map[string]any)
					if !ok {
						dictionaryValidation(w, k, "Invalid property.")
						return
					}
					id, ok := intInput(p["property_id"])
					if !ok {
						dictionaryValidation(w, k+".property_id", "Invalid property id.")
						return
					}
					actual, ok := operationDecimal(p["actual"])
					if !ok || actual.Cmp(stock.Int(0)) < 0 {
						dictionaryValidation(w, k+".actual", "Укажите, сколько на самом деле")
						return
					}
					row.Properties = append(row.Properties, store.OperationPart{PropertyID: id, Amount: actual})
				}
			}
			input = append(input, row)
		}
		out, err := s.CorrectStock(r.Context(), actor, comment, input, clientIP(r), r.UserAgent())
		if err != nil {
			var v *store.OperationValidation
			switch {
			case errors.Is(err, store.ErrNotFound):
				jsonResponse(w, 404, map[string]string{"message": "Not Found"})
			case errors.Is(err, store.ErrForbidden):
				jsonResponse(w, 403, map[string]string{"message": "Forbidden"})
			case errors.As(err, &v) || errors.Is(err, store.ErrCodedReplenishment) || errors.Is(err, store.ErrInvalidQuantity):
				dictionaryValidation(w, "payload", err.Error())
			default:
				internalError(w, err)
			}
			return
		}
		jsonResponse(w, 201, map[string]any{"data": out})
	}
}
