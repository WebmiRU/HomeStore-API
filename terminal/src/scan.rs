//! Keyboard-wedge input: terminals expose characters, not browser physical key codes.
use std::time::{Duration, Instant};

pub const QUIET: Duration = Duration::from_millis(100);
pub const MIN_CODE: usize = 8;
pub const MAX_CODE: usize = 256;

/// Recover the usual Latin/US key positions from standard Russian ЙЦУКЕН.
/// Punctuation with identical output from different physical keys cannot
/// always be reconstructed in a terminal; letters, digits and UUIDs can.
pub fn latin_code(value: &str) -> String {
    const RU: &str = "йцукенгшщзхъфывапролджэячсмитьбюёЙЦУКЕНГШЩЗХЪФЫВАПРОЛДЖЭЯЧСМИТЬБЮЁ";
    const EN: &str = "qwertyuiop[]asdfghjkl;'zxcvbnm,.`QWERTYUIOP{}ASDFGHJKL:\"ZXCVBNM<>~";
    value
        .chars()
        .map(|c| {
            RU.chars()
                .position(|v| v == c)
                .and_then(|i| EN.chars().nth(i))
                .unwrap_or(match c {
                    '№' => '#',
                    '₽' => '$',
                    _ => c,
                })
        })
        .collect()
}

#[derive(Default)]
pub struct Burst {
    pub text: String,
    last: Option<Instant>,
    pub overflow: bool,
    slow: bool,
}
impl Burst {
    pub fn push(&mut self, c: char, now: Instant) {
        if self
            .last
            .is_some_and(|last| now.saturating_duration_since(last) >= QUIET)
        {
            self.slow = true;
        }
        self.last = Some(now);
        if self.overflow {
            return;
        }
        if self.text.chars().count() >= 1000 {
            self.overflow = true;
            self.text.clear();
        } else {
            self.text.push(c);
        }
    }
    pub fn pending(&self) -> bool {
        self.last.is_some()
    }
    pub fn remaining(&self, now: Instant) -> Duration {
        self.last
            .map(|t| QUIET.saturating_sub(now.saturating_duration_since(t)))
            .unwrap_or_default()
    }
    pub fn looks_like_code(&self) -> bool {
        if self.overflow {
            return true;
        }
        let count = self.text.chars().count();
        if count < MIN_CODE || self.text.chars().any(char::is_whitespace) {
            return false;
        }
        let latin = latin_code(&self.text);
        let uuid = latin.len() == 36
            && latin.bytes().enumerate().all(|(i, c)| {
                if matches!(i, 8 | 13 | 18 | 23) {
                    c == b'-'
                } else {
                    c.is_ascii_hexdigit()
                }
            });
        uuid || latin.bytes().all(|c| c.is_ascii_digit()) || !self.slow
    }
    pub fn take(&mut self) -> String {
        self.last = None;
        self.overflow = false;
        self.slow = false;
        std::mem::take(&mut self.text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn russian_scanner_uuid() {
        assert_eq!(
            latin_code("01ф29ф70-в802-77аи-и33ф-6сиу4ис6ав1с"),
            "01a29a70-d802-77fb-b33a-6cbe4bc6fd1c"
        );
        assert_eq!(latin_code("ФЫВЙЦУ"), "ASDQWE");
        assert_eq!(latin_code("0123456789012"), "0123456789012");
        assert_eq!(latin_code("abc-123"), "abc-123");
    }
    #[test]
    fn complete_burst_is_detected_without_rendering_characters() {
        let start = Instant::now();
        let mut b = Burst::default();
        for c in "01ф29ф70-в802".chars() {
            b.push(c, start);
        }
        assert!(b.looks_like_code());
        assert_eq!(b.remaining(start), QUIET);
        assert!(b.remaining(start + QUIET).is_zero());
        assert_eq!(b.take(), "01ф29ф70-в802");
        assert!(!b.pending());
    }
}
