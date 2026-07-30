//! Normalize stage: payee cleanup (ARCHITECTURE § 8 stage 2). Amount sign
//! normalization already happened in the parser's column mapping — by the
//! time a `StagedTransaction` exists, negative always means outflow.
//!
//! Rules, applied in order and covered by tests:
//! 1. collapse whitespace runs, trim;
//! 2. drop card-number noise tokens: runs of 4+ digits and masked fragments
//!    (`XXXX-1234`, `****1234`, `#1234`), including a bare trailing `#`;
//! 3. if what remains is SHOUTING (letters, no lowercase), title-case it.

use crate::staging::StagedTransaction;

/// Fill `payee` from `payee_raw` for a whole batch.
pub fn normalize(staged: &mut [StagedTransaction]) {
    for txn in staged {
        txn.payee = normalize_payee(&txn.payee_raw);
    }
}

/// Clean one raw payee string. Falls back to the whitespace-collapsed
/// original when the rules would delete everything.
#[must_use]
pub fn normalize_payee(raw: &str) -> String {
    let collapsed: Vec<&str> = raw.split_whitespace().collect();
    let kept: Vec<&str> = collapsed
        .iter()
        .copied()
        .filter(|token| !is_card_noise(token))
        .collect();
    let tokens = if kept.is_empty() { &collapsed } else { &kept };
    let joined = tokens.join(" ");
    if joined.chars().any(|c| c.is_lowercase()) {
        joined
    } else {
        title_case(&joined)
    }
}

/// Card-number-ish tokens: ≥ 4 digits total and nothing but digits, masking
/// characters (`x`/`X`/`*`/`#`) and separators; or a bare `#`.
fn is_card_noise(token: &str) -> bool {
    if token == "#" {
        return true;
    }
    let digits = token.chars().filter(char::is_ascii_digit).count();
    digits >= 4
        && token
            .chars()
            .all(|c| c.is_ascii_digit() || matches!(c, 'x' | 'X' | '*' | '#' | '-'))
}

/// Uppercase every letter that starts a word (after space, `-`, `.`, `*`,
/// …), lowercase the rest. Digits do not start a new word (`RT4Y7` →
/// `Rt4y7`).
fn title_case(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut boundary = true;
    for c in input.chars() {
        if c.is_alphabetic() {
            if boundary {
                out.extend(c.to_uppercase());
            } else {
                out.extend(c.to_lowercase());
            }
            boundary = false;
        } else {
            out.push(c);
            boundary = !c.is_ascii_digit();
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_normalize_payee() {
        assert_eq!(
            normalize_payee("  KOPITIAM   PTE   LTD  "),
            "Kopitiam Pte Ltd"
        );
        assert_eq!(
            normalize_payee("AMAZON.COM*RT4Y7 XXXX-1234"),
            "Amazon.Com*Rt4y7"
        );
        assert_eq!(normalize_payee("NTUC FP 12345678 SI NG"), "Ntuc Fp Si Ng");
        assert_eq!(normalize_payee("Grab *ride 4512"), "Grab *ride");
        assert_eq!(normalize_payee("CARD ****9876"), "Card");
        assert_eq!(normalize_payee("7-ELEVEN #40321"), "7-Eleven");
        assert_eq!(normalize_payee("Already Clean"), "Already Clean");
        assert_eq!(
            normalize_payee("1234 5678"),
            "1234 5678",
            "all-noise keeps original"
        );
    }
}
