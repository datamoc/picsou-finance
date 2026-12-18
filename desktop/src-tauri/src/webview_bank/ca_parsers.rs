//! Crédit Agricole: turns the bank's `synthesis/contract/data` answers into the accounts the backend
//! imports. Fails closed: a shape or an amount not seen on the real site is refused, never guessed.
//!
//! Observed (2026-12-18, structure only): one JSON object per `code_grande_famille`, each holding the
//! lists `COMPTES`, `PLACEMENTS`, `EPARGNE`, `CREDITS`, `ASSURANCES`; an item carries `code_produit`,
//! `numero_compte`, `libelle_produit_commercial`, `code_devise`, `solde` (text). Not observed: how
//! `solde` writes a number, so only an unambiguous writing is accepted.

use rust_decimal::Decimal;
use serde::Serialize;
use serde_json::Value;

/// Product code of the current account ("Compte de Dépôt").
const CODE_CURRENT_ACCOUNT: &str = "00001";
/// Product code of the PER ("PERI CTO Gestion Libre").
const CODE_PER: &str = "03037";
/// The cash account (DAV) attached to a PER: money, so a current account in Picsou.
const CODE_PER_CASH: &str = "03039";

const MAX_NAME_CHARS: usize = 100;
const MAX_ITEMS: usize = 100;

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NormalizedAccount {
    pub external_id: String,
    pub kind: &'static str,
    pub name: String,
    pub balance: Decimal,
    pub currency: String,
    pub snapshot_complete: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UnsupportedProduct {
    pub external_id: String,
    pub family_code: String,
}

#[derive(Debug, Default)]
pub struct Parsed {
    pub accounts: Vec<NormalizedAccount>,
    pub unsupported: Vec<UnsupportedProduct>,
}

/// `Err` carries the error code the backend understands.
pub type ParseError = &'static str;

pub fn loads(text: &str) -> Result<Value, ParseError> {
    serde_json::from_str(text).map_err(|_| "UPSTREAM_FORMAT_CHANGED")
}

/// Reads an amount only when its writing is unambiguous: optional sign, digits (spaces between
/// groups allowed), then at most one `,` or `.` followed by one or two digits. `1.234` or `1,234.56`
/// could mean two things, so they are refused.
pub fn parse_amount(text: &str) -> Option<Decimal> {
    let cleaned: String = text
        .trim()
        .chars()
        .filter(|c| !matches!(c, ' ' | '\u{a0}' | '\u{202f}'))
        .map(|c| if c == '\u{2212}' { '-' } else { c })
        .collect();
    let (negative, unsigned) = match cleaned.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, cleaned.strip_prefix('+').unwrap_or(&cleaned)),
    };
    let (whole, fraction, fraction_len) = match unsigned.find([',', '.']) {
        Some(at) => (&unsigned[..at], &unsigned[at + 1..], 1..=2),
        None => (unsigned, "", 0..=0),
    };
    let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    let well_formed = !whole.is_empty()
        && whole.len() <= 15
        && digits(whole)
        && digits(fraction)
        && fraction_len.contains(&fraction.len());
    if !well_formed {
        return None;
    }
    let mut value: Decimal = format!("{whole}.{fraction}0").parse().ok()?;
    if negative {
        value.set_sign_negative(true);
    }
    Some(value.round_dp(2))
}

fn text<'a>(item: &'a Value, key: &str) -> Option<&'a str> {
    item.get(key)?
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

/// The balance as the bank wrote it: a JSON number (what the real site sends) or a string.
/// A number goes through its own decimal text, never through a float calculation.
fn balance_text(item: &Value) -> Option<String> {
    match item.get("solde")? {
        Value::Number(n) => Some(n.to_string()),
        Value::String(s) => Some(s.trim().to_owned()).filter(|s| !s.is_empty()),
        _ => None,
    }
}

/// Parses the answer for one family (`COMPTES` or `PLACEMENTS`): the list under that key.
pub fn parse_family(root: &Value, family: &str) -> Result<Parsed, ParseError> {
    let list = root
        .get(family)
        .and_then(Value::as_array)
        .ok_or("UPSTREAM_FORMAT_CHANGED")?;
    if list.len() > MAX_ITEMS {
        return Err("UPSTREAM_FORMAT_CHANGED");
    }
    let mut parsed = Parsed::default();
    // Value-free trace: field names and counts only, never an amount, a number or a label.
    let key_names = |v: Option<&serde_json::Value>| -> Vec<String> {
        v.and_then(|v| v.as_object())
            .map(|o| o.keys().cloned().collect())
            .unwrap_or_default()
    };
    tracing::info!(
        family,
        top_level_keys = ?key_names(Some(root)),
        items = list.len(),
        first_item_keys = ?key_names(list.first()),
        "Crédit Agricole family read"
    );
    for item in list {
        let code = text(item, "code_produit").ok_or("UPSTREAM_FORMAT_CHANGED")?;
        let number = text(item, "numero_compte").ok_or("UPSTREAM_FORMAT_CHANGED")?;
        if !number.bytes().all(|b| b.is_ascii_alphanumeric()) || number.len() > 40 {
            return Err("UPSTREAM_FORMAT_CHANGED");
        }
        let external_id = format!("{code}-{number}");
        let kind = match code {
            CODE_CURRENT_ACCOUNT | CODE_PER_CASH => "CURRENT_ACCOUNT",
            CODE_PER => "PER",
            _ => {
                tracing::info!(
                    family,
                    product_code = code,
                    "Crédit Agricole product not imported: kind not supported"
                );
                parsed.unsupported.push(UnsupportedProduct {
                    external_id,
                    family_code: family.to_owned(),
                });
                continue;
            }
        };
        // A product the bank does not value yet has no balance: not imported, never a false zero.
        let Some(balance) = balance_text(item) else {
            let solde_json_type = match item.get("solde") {
                None => "absent",
                Some(Value::Null) => "null",
                Some(Value::String(_)) => "empty string",
                Some(Value::Number(_)) => "number",
                Some(_) => "other",
            };
            tracing::info!(
                family,
                product_code = code,
                solde_json_type,
                "Crédit Agricole product not imported: no balance text"
            );
            parsed.unsupported.push(UnsupportedProduct {
                external_id,
                family_code: family.to_owned(),
            });
            continue;
        };
        let balance = parse_amount(&balance).ok_or("UPSTREAM_FORMAT_CHANGED")?;
        let name = text(item, "libelle_produit_commercial")
            .or_else(|| text(item, "libelle"))
            .unwrap_or("Crédit Agricole")
            .chars()
            .take(MAX_NAME_CHARS)
            .collect();
        parsed.accounts.push(NormalizedAccount {
            external_id,
            kind,
            name,
            balance,
            currency: text(item, "code_devise").unwrap_or("EUR").to_owned(),
            snapshot_complete: true,
        });
    }
    Ok(parsed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn dec(s: &str) -> Decimal {
        s.parse().unwrap()
    }

    #[test]
    fn amounts_are_read_only_when_unambiguous() {
        assert_eq!(parse_amount("1234.56"), Some(dec("1234.56")));
        assert_eq!(parse_amount("1 234,56"), Some(dec("1234.56")));
        assert_eq!(parse_amount("1\u{a0}234,5"), Some(dec("1234.50")));
        assert_eq!(parse_amount("-12,50"), Some(dec("-12.50")));
        assert_eq!(parse_amount("\u{2212}12.5"), Some(dec("-12.5")));
        assert_eq!(parse_amount("42"), Some(dec("42")));
        for refused in [
            "", "-", "1.234", "1,234.56", "1.234,56", "12,5 €", "abc", "1e3", ",5", "1,", "--1",
        ] {
            assert_eq!(parse_amount(refused), None, "{refused:?}");
        }
    }

    #[test]
    fn the_current_account_and_the_per_are_imported_and_the_rest_is_listed() {
        let root = json!({
            "COMPTES": [
                { "code_produit": "00001", "numero_compte": "11111111111", "solde": "-12,50",
                  "libelle_produit_commercial": "Compte de Dépôt", "code_devise": "EUR" },
                { "code_produit": "03039", "numero_compte": "22222222222", "solde": "5,00",
                  "libelle_produit_commercial": "DAV dédié PER", "code_devise": "EUR" },
                { "code_produit": "00001", "numero_compte": "33333333333",
                  "libelle_produit_commercial": "Compte non valorisé" }
            ],
        });
        let parsed = parse_family(&root, "COMPTES").unwrap();
        assert_eq!(parsed.accounts.len(), 2);
        assert_eq!(parsed.accounts[0].external_id, "00001-11111111111");
        assert_eq!(parsed.accounts[0].kind, "CURRENT_ACCOUNT");
        assert_eq!(parsed.accounts[0].balance, dec("-12.50"));
        let listed: Vec<_> = parsed.unsupported.iter().map(|u| &*u.external_id).collect();
        assert_eq!(parsed.accounts[1].external_id, "03039-22222222222");
        assert_eq!(parsed.accounts[1].kind, "CURRENT_ACCOUNT");
        assert_eq!(listed, ["00001-33333333333"]);
    }

    #[test]
    fn a_balance_sent_as_a_json_number_is_read() {
        let root = json!({
            "COMPTES": [
                { "code_produit": "00001", "numero_compte": "1", "solde": -12.5 },
                { "code_produit": "00001", "numero_compte": "2", "solde": 1000 }
            ],
        });
        let parsed = parse_family(&root, "COMPTES").unwrap();
        assert_eq!(parsed.accounts[0].balance, dec("-12.5"));
        assert_eq!(parsed.accounts[1].balance, dec("1000"));
        assert!(parsed.unsupported.is_empty());
    }

    #[test]
    fn a_per_is_a_per() {
        let root = json!({ "PLACEMENTS": [
            { "code_produit": "03037", "numero_compte": "44444444444", "solde": "1000,00",
              "libelle_produit_commercial": "PERI CTO Gestion Libre", "code_devise": "EUR" }
        ]});
        let parsed = parse_family(&root, "PLACEMENTS").unwrap();
        assert_eq!(parsed.accounts[0].kind, "PER");
        assert_eq!(parsed.accounts[0].balance, dec("1000"));
    }

    #[test]
    fn a_shape_or_amount_not_seen_fails_the_read() {
        let missing = json!({ "PLACEMENTS": [] });
        assert_eq!(
            parse_family(&missing, "COMPTES").unwrap_err(),
            "UPSTREAM_FORMAT_CHANGED"
        );
        let ambiguous = json!({ "COMPTES": [
            { "code_produit": "00001", "numero_compte": "1", "solde": "1.234" }
        ]});
        assert_eq!(
            parse_family(&ambiguous, "COMPTES").unwrap_err(),
            "UPSTREAM_FORMAT_CHANGED"
        );
        let no_code = json!({ "COMPTES": [{ "numero_compte": "1", "solde": "1,00" }] });
        assert_eq!(
            parse_family(&no_code, "COMPTES").unwrap_err(),
            "UPSTREAM_FORMAT_CHANGED"
        );
        let odd_number = json!({ "COMPTES": [
            { "code_produit": "00001", "numero_compte": "1/../2", "solde": "1,00" }
        ]});
        assert_eq!(
            parse_family(&odd_number, "COMPTES").unwrap_err(),
            "UPSTREAM_FORMAT_CHANGED"
        );
    }
}
