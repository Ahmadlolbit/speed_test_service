use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ed25519_dalek::{Signature, VerifyingKey};
use serde_json::{Map, Value};
use uuid::Uuid;

use crate::config::DEV_ISSUER;

use super::Refusal;

pub const MAX_TOKEN_BYTES: usize = 4096;
const LAST_MOMENT: f64 = 253_402_300_799.0;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Caller {
    pub jti: Uuid,
    pub iss: String,
    pub sub: Option<String>,
    pub expires_at: SystemTime,
}

#[derive(Clone, Debug)]
pub struct Verifier {
    keys: Vec<VerifyingKey>,
    dev_key: Option<VerifyingKey>,
    issuers: Vec<String>,
    audience: String,
    leeway: Duration,
}

impl Verifier {
    pub fn new(
        keys: Vec<VerifyingKey>,
        issuers: Vec<String>,
        audience: String,
        leeway: Duration,
    ) -> Verifier {
        Verifier {
            keys,
            dev_key: None,
            issuers,
            audience,
            leeway,
        }
    }

    pub fn with_dev_key(mut self, dev_key: VerifyingKey) -> Verifier {
        self.dev_key = Some(dev_key);
        self
    }

    pub fn verify(&self, token: &str, now: SystemTime) -> Result<Caller, Refusal> {
        if token.len() > MAX_TOKEN_BYTES {
            return Err(Refusal::Malformed);
        }
        let parts: Vec<&str> = token.split('.').collect();
        let [header, payload, signature] = parts.as_slice() else {
            return Err(Refusal::Malformed);
        };
        let header = object(header)?;
        if header.contains_key("crit") {
            return Err(Refusal::Malformed);
        }
        let signature = URL_SAFE_NO_PAD
            .decode(signature)
            .map_err(|_| Refusal::Malformed)?;
        if header.get("alg").and_then(Value::as_str) != Some("EdDSA") {
            return Err(Refusal::Signature);
        }
        let signature = Signature::from_slice(&signature).map_err(|_| Refusal::Signature)?;
        let signed = &token[..token.len() - parts[2].len() - 1];
        let signs = |key: &VerifyingKey| key.verify_strict(signed.as_bytes(), &signature).is_ok();
        let by_dev_key = if self.keys.iter().any(signs) {
            false
        } else if self.dev_key.as_ref().is_some_and(signs) {
            true
        } else {
            return Err(Refusal::Signature);
        };
        let claims = object(payload)?;
        self.caller(&claims, seconds_since_epoch(now), by_dev_key)
    }

    fn caller(
        &self,
        claims: &Map<String, Value>,
        now: f64,
        by_dev_key: bool,
    ) -> Result<Caller, Refusal> {
        let leeway = self.leeway.as_secs_f64();
        let exp = claims
            .get("exp")
            .map(numeric_date)
            .ok_or(Refusal::Malformed)??;
        let mut starts = Vec::new();
        for name in ["nbf", "iat"] {
            if let Some(value) = claims.get(name) {
                starts.push(numeric_date(value)?);
            }
        }
        if now > exp + leeway {
            return Err(Refusal::Expired);
        }
        if starts.iter().any(|start| *start > now + leeway) {
            return Err(Refusal::NotYet);
        }
        let audience_matches = match claims.get("aud") {
            Some(Value::String(audience)) => *audience == self.audience,
            Some(Value::Array(audiences)) => audiences
                .iter()
                .any(|audience| audience.as_str() == Some(self.audience.as_str())),
            _ => false,
        };
        if !audience_matches {
            return Err(Refusal::Audience);
        }
        let iss = claims
            .get("iss")
            .and_then(Value::as_str)
            .ok_or(Refusal::Issuer)?
            .to_string();
        let allowed = if by_dev_key {
            iss == DEV_ISSUER
        } else {
            iss != DEV_ISSUER && (self.issuers.is_empty() || self.issuers.contains(&iss))
        };
        if !allowed {
            return Err(Refusal::Issuer);
        }
        let jti = claims
            .get("jti")
            .and_then(Value::as_str)
            .filter(|jti| jti.len() == 36)
            .and_then(|jti| Uuid::try_parse(jti).ok())
            .ok_or(Refusal::Malformed)?;
        let sub = match claims.get("sub") {
            None => None,
            Some(Value::String(sub)) => Some(sub.clone()),
            Some(_) => return Err(Refusal::Malformed),
        };
        Ok(Caller {
            jti,
            iss,
            sub,
            expires_at: moment(exp),
        })
    }
}

fn object(part: &str) -> Result<Map<String, Value>, Refusal> {
    let bytes = URL_SAFE_NO_PAD
        .decode(part)
        .map_err(|_| Refusal::Malformed)?;
    match serde_json::from_slice(&bytes) {
        Ok(Value::Object(object)) => Ok(object),
        _ => Err(Refusal::Malformed),
    }
}

fn numeric_date(value: &Value) -> Result<f64, Refusal> {
    value
        .as_f64()
        .filter(|seconds| (0.0..=LAST_MOMENT).contains(seconds))
        .ok_or(Refusal::Malformed)
}

fn seconds_since_epoch(now: SystemTime) -> f64 {
    now.duration_since(UNIX_EPOCH)
        .map(|since| since.as_secs_f64())
        .unwrap_or(0.0)
}

fn moment(seconds: f64) -> SystemTime {
    Duration::try_from_secs_f64(seconds)
        .ok()
        .and_then(|since| UNIX_EPOCH.checked_add(since))
        .unwrap_or(UNIX_EPOCH)
}

#[cfg(test)]
pub mod tests {
    use ed25519_dalek::{Signer, SigningKey, Verifier as _};
    use serde_json::json;

    use super::*;

    pub const NOW: u64 = 1_800_000_000;
    const JTI: &str = "0b9e3a4c-5d2f-4e8a-9c1b-7f6d5e4c3b2a";

    pub fn signing_key(seed: u8) -> SigningKey {
        SigningKey::from_bytes(&[seed; 32])
    }

    pub fn encode(value: &Value) -> String {
        URL_SAFE_NO_PAD.encode(serde_json::to_vec(value).unwrap())
    }

    pub fn sign(key: &SigningKey, header: &Value, claims: &Value) -> String {
        let signed = format!("{}.{}", encode(header), encode(claims));
        let signature = key.sign(signed.as_bytes());
        format!("{signed}.{}", URL_SAFE_NO_PAD.encode(signature.to_bytes()))
    }

    pub fn claims() -> Value {
        json!({
            "iss": "brand-a",
            "aud": "speed-test",
            "sub": "100200300",
            "jti": JTI,
            "iat": NOW,
            "exp": NOW + 300,
        })
    }

    fn eddsa() -> Value {
        json!({"alg": "EdDSA", "typ": "JWT"})
    }

    fn verifier() -> Verifier {
        Verifier::new(
            vec![signing_key(1).verifying_key()],
            Vec::new(),
            "speed-test".to_string(),
            Duration::from_secs(10),
        )
    }

    fn at(seconds: u64) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(seconds)
    }

    fn check(token: &str) -> Result<Caller, Refusal> {
        verifier().verify(token, at(NOW))
    }

    fn with(change: impl FnOnce(&mut Map<String, Value>)) -> String {
        let mut claims = claims();
        change(claims.as_object_mut().unwrap());
        sign(&signing_key(1), &eddsa(), &claims)
    }

    #[test]
    fn a_good_token_gives_its_caller() {
        let caller = check(&sign(&signing_key(1), &eddsa(), &claims())).unwrap();
        assert_eq!(
            caller,
            Caller {
                jti: Uuid::parse_str(JTI).unwrap(),
                iss: "brand-a".to_string(),
                sub: Some("100200300".to_string()),
                expires_at: at(NOW + 300),
            }
        );
    }

    #[test]
    fn any_listed_key_may_sign() {
        let verifier = Verifier::new(
            vec![
                signing_key(1).verifying_key(),
                signing_key(2).verifying_key(),
            ],
            Vec::new(),
            "speed-test".to_string(),
            Duration::from_secs(10),
        );
        let token = sign(&signing_key(2), &eddsa(), &claims());
        assert!(verifier.verify(&token, at(NOW)).is_ok());
    }

    #[test]
    fn a_token_must_have_three_base64url_parts_of_json_objects() {
        let good = sign(&signing_key(1), &eddsa(), &claims());
        let parts: Vec<&str> = good.split('.').collect();
        let cases = [
            String::new(),
            "abc".to_string(),
            format!("{}.{}", parts[0], parts[1]),
            format!("{good}.x"),
            format!("{}=.{}.{}", parts[0], parts[1], parts[2]),
            format!("{}.{}.{}", parts[0], parts[1], "!!!"),
            format!("{}.{}.{}", URL_SAFE_NO_PAD.encode("[]"), parts[1], parts[2]),
            format!(
                "{}.{}.{}",
                URL_SAFE_NO_PAD.encode("not json"),
                parts[1],
                parts[2]
            ),
        ];
        for token in cases {
            assert_eq!(check(&token), Err(Refusal::Malformed), "{token}");
        }
    }

    #[test]
    fn a_token_over_4096_bytes_is_refused() {
        let token = with(|claims| {
            claims.insert("pad".to_string(), json!("x".repeat(4000)));
        });
        assert!(token.len() > MAX_TOKEN_BYTES);
        assert_eq!(check(&token), Err(Refusal::Malformed));
    }

    #[test]
    fn only_eddsa_is_accepted() {
        for header in [
            json!({"alg": "none"}),
            json!({"alg": "HS256"}),
            json!({"alg": "eddsa"}),
            json!({"typ": "JWT"}),
        ] {
            let token = sign(&signing_key(1), &header, &claims());
            assert_eq!(check(&token), Err(Refusal::Signature), "{header}");
        }
        let unsigned = format!("{}.{}.", encode(&json!({"alg": "none"})), encode(&claims()));
        assert_eq!(check(&unsigned), Err(Refusal::Signature));
    }

    #[test]
    fn a_changed_payload_breaks_the_signature() {
        let good = sign(&signing_key(1), &eddsa(), &claims());
        let parts: Vec<&str> = good.split('.').collect();
        let mut changed = claims();
        changed["sub"] = json!("999");
        let token = format!("{}.{}.{}", parts[0], encode(&changed), parts[2]);
        assert_eq!(check(&token), Err(Refusal::Signature));
    }

    #[test]
    fn a_signature_by_an_unknown_key_is_refused() {
        let token = sign(&signing_key(9), &eddsa(), &claims());
        assert_eq!(check(&token), Err(Refusal::Signature));
    }

    #[test]
    fn a_signature_of_the_wrong_length_is_refused() {
        let good = sign(&signing_key(1), &eddsa(), &claims());
        let (signed, signature) = good.rsplit_once('.').unwrap();
        let signature = URL_SAFE_NO_PAD.decode(signature).unwrap();
        let cut = format!("{signed}.{}", URL_SAFE_NO_PAD.encode(&signature[..63]));
        assert_eq!(check(&cut), Err(Refusal::Signature));
    }

    #[test]
    fn a_token_signed_for_the_all_zero_key_is_refused() {
        let weak = VerifyingKey::from_bytes(&[0; 32]).unwrap();
        let verifier = Verifier::new(
            vec![weak],
            Vec::new(),
            "speed-test".to_string(),
            Duration::from_secs(10),
        );
        let mut order_two = [0xff; 32];
        order_two[0] = 0xec;
        order_two[31] = 0x7f;
        let mut identity = [0; 32];
        identity[0] = 1;
        let mut negative_zero = [0; 32];
        negative_zero[31] = 0x80;
        let mut forged_by_lax_check = 0;
        for attempt in 0..64 {
            let mut claims = claims();
            claims["attempt"] = json!(attempt);
            let signed = format!("{}.{}", encode(&eddsa()), encode(&claims));
            for r in [identity, order_two, [0; 32], negative_zero] {
                let mut bytes = [0u8; 64];
                bytes[..32].copy_from_slice(&r);
                let signature = Signature::from_bytes(&bytes);
                if weak.verify(signed.as_bytes(), &signature).is_ok() {
                    forged_by_lax_check += 1;
                }
                let token = format!("{signed}.{}", URL_SAFE_NO_PAD.encode(bytes));
                assert_eq!(verifier.verify(&token, at(NOW)), Err(Refusal::Signature));
            }
        }
        assert!(forged_by_lax_check > 0);
    }

    #[test]
    fn a_token_ends_at_exp_plus_the_leeway() {
        let token = sign(&signing_key(1), &eddsa(), &claims());
        let verifier = verifier();
        assert!(verifier.verify(&token, at(NOW + 300)).is_ok());
        assert!(verifier.verify(&token, at(NOW + 310)).is_ok());
        assert_eq!(
            verifier.verify(&token, at(NOW + 311)),
            Err(Refusal::Expired)
        );
        let strict = Verifier::new(
            vec![signing_key(1).verifying_key()],
            Vec::new(),
            "speed-test".to_string(),
            Duration::ZERO,
        );
        assert_eq!(strict.verify(&token, at(NOW + 301)), Err(Refusal::Expired));
    }

    #[test]
    fn nbf_and_iat_may_be_at_most_the_leeway_ahead() {
        for name in ["nbf", "iat"] {
            let inside = with(|claims| {
                claims.insert(name.to_string(), json!(NOW + 10));
            });
            assert!(check(&inside).is_ok(), "{name}");
            let outside = with(|claims| {
                claims.insert(name.to_string(), json!(NOW + 11));
            });
            assert_eq!(check(&outside), Err(Refusal::NotYet), "{name}");
            let text = with(|claims| {
                claims.insert(name.to_string(), json!("soon"));
            });
            assert_eq!(check(&text), Err(Refusal::Malformed), "{name}");
        }
        let without = with(|claims| {
            claims.remove("iat");
        });
        assert!(check(&without).is_ok());
    }

    #[test]
    fn times_must_be_numbers_from_0_to_the_end_of_year_9999() {
        for name in ["exp", "nbf", "iat"] {
            for value in [
                json!(-1),
                json!(-0.5),
                json!(253_402_300_800_u64),
                json!(1e300),
                json!(u64::MAX),
                json!(true),
                json!({}),
            ] {
                let token = with(|claims| {
                    claims.insert(name.to_string(), value.clone());
                });
                assert_eq!(check(&token), Err(Refusal::Malformed), "{name} {value}");
            }
        }
        let far = with(|claims| {
            claims.insert("exp".to_string(), json!(253_402_300_799_u64));
        });
        assert!(check(&far).is_ok());
        let zero = with(|claims| {
            claims.insert("nbf".to_string(), json!(0));
            claims.insert("iat".to_string(), json!(0));
        });
        assert!(check(&zero).is_ok());
    }

    #[test]
    fn a_header_with_crit_is_malformed() {
        for crit in [json!(["exp"]), json!([]), json!(null)] {
            let header = json!({"alg": "EdDSA", "typ": "JWT", "crit": crit});
            let token = sign(&signing_key(1), &header, &claims());
            assert_eq!(check(&token), Err(Refusal::Malformed), "{crit}");
        }
    }

    #[test]
    fn a_token_of_4096_bytes_passes_and_4097_fails() {
        let sized = |length: usize| {
            (0..64)
                .flat_map(|kid| (0..4000).map(move |pad| (kid, pad)))
                .map(|(kid, pad)| {
                    let header = json!({"alg": "EdDSA", "typ": "JWT", "kid": "k".repeat(kid)});
                    let mut claims = claims();
                    claims["pad"] = json!("x".repeat(pad));
                    sign(&signing_key(1), &header, &claims)
                })
                .find(|token| token.len() == length)
                .unwrap()
        };
        assert!(check(&sized(MAX_TOKEN_BYTES)).is_ok());
        assert_eq!(check(&sized(MAX_TOKEN_BYTES + 1)), Err(Refusal::Malformed));
    }

    #[test]
    fn exp_must_be_a_number() {
        for exp in [json!("1800000300"), json!(null), json!([1])] {
            let token = with(|claims| {
                claims.insert("exp".to_string(), exp.clone());
            });
            assert_eq!(check(&token), Err(Refusal::Malformed), "{exp}");
        }
        let missing = with(|claims| {
            claims.remove("exp");
        });
        assert_eq!(check(&missing), Err(Refusal::Malformed));
        let fraction = with(|claims| {
            claims.insert("exp".to_string(), json!(NOW as f64 + 0.5));
        });
        assert!(check(&fraction).is_ok());
    }

    #[test]
    fn jti_must_be_a_uuid() {
        for jti in [
            json!("not-a-uuid"),
            json!("0b9e3a4c5d2f4e8a9c1b7f6d5e4c3b2a"),
            json!("{0b9e3a4c-5d2f-4e8a-9c1b-7f6d5e4c3b2a}"),
            json!(42),
        ] {
            let token = with(|claims| {
                claims.insert("jti".to_string(), jti.clone());
            });
            assert_eq!(check(&token), Err(Refusal::Malformed), "{jti}");
        }
        let missing = with(|claims| {
            claims.remove("jti");
        });
        assert_eq!(check(&missing), Err(Refusal::Malformed));
    }

    #[test]
    fn sub_is_optional_text() {
        let missing = with(|claims| {
            claims.remove("sub");
        });
        assert_eq!(check(&missing).unwrap().sub, None);
        let number = with(|claims| {
            claims.insert("sub".to_string(), json!(100200300));
        });
        assert_eq!(check(&number), Err(Refusal::Malformed));
    }

    #[test]
    fn aud_as_text_or_as_a_list_must_hold_the_audience() {
        for aud in [json!("speed-test"), json!(["other", "speed-test"])] {
            let token = with(|claims| {
                claims.insert("aud".to_string(), aud.clone());
            });
            assert!(check(&token).is_ok(), "{aud}");
        }
        for aud in [
            json!("other"),
            json!(["other"]),
            json!([]),
            json!("Speed-Test"),
            json!(1),
            json!([["speed-test"]]),
        ] {
            let token = with(|claims| {
                claims.insert("aud".to_string(), aud.clone());
            });
            assert_eq!(check(&token), Err(Refusal::Audience), "{aud}");
        }
        let missing = with(|claims| {
            claims.remove("aud");
        });
        assert_eq!(check(&missing), Err(Refusal::Audience));
    }

    #[test]
    fn the_audience_is_the_setting() {
        let verifier = Verifier::new(
            vec![signing_key(1).verifying_key()],
            Vec::new(),
            "other".to_string(),
            Duration::from_secs(10),
        );
        let token = sign(&signing_key(1), &eddsa(), &claims());
        assert_eq!(verifier.verify(&token, at(NOW)), Err(Refusal::Audience));
    }

    #[test]
    fn iss_must_be_there_and_listed_when_a_list_is_set() {
        let missing = with(|claims| {
            claims.remove("iss");
        });
        assert_eq!(check(&missing), Err(Refusal::Issuer));
        let number = with(|claims| {
            claims.insert("iss".to_string(), json!(7));
        });
        assert_eq!(check(&number), Err(Refusal::Issuer));

        let listed = Verifier::new(
            vec![signing_key(1).verifying_key()],
            vec!["brand-a".to_string(), "brand-c".to_string()],
            "speed-test".to_string(),
            Duration::from_secs(10),
        );
        let brand_a = sign(&signing_key(1), &eddsa(), &claims());
        assert_eq!(listed.verify(&brand_a, at(NOW)).unwrap().iss, "brand-a");
        let mut other = claims();
        other["iss"] = json!("brand-b");
        let brand_b = sign(&signing_key(1), &eddsa(), &other);
        assert_eq!(listed.verify(&brand_b, at(NOW)), Err(Refusal::Issuer));
        assert!(check(&brand_b).is_ok());
    }

    #[test]
    fn only_the_dev_key_signs_the_dev_issuer_and_it_signs_nothing_else() {
        let verifier = Verifier::new(
            vec![signing_key(1).verifying_key()],
            vec!["brand-a".to_string()],
            "speed-test".to_string(),
            Duration::from_secs(10),
        )
        .with_dev_key(signing_key(5).verifying_key());
        let mut dev = claims();
        dev["iss"] = json!("dev");
        dev["sub"] = json!("dev");

        let by_dev_key = sign(&signing_key(5), &eddsa(), &dev);
        assert_eq!(verifier.verify(&by_dev_key, at(NOW)).unwrap().iss, "dev");

        let dev_key_as_brand = sign(&signing_key(5), &eddsa(), &claims());
        assert_eq!(
            verifier.verify(&dev_key_as_brand, at(NOW)),
            Err(Refusal::Issuer)
        );

        let listed_key_as_dev = sign(&signing_key(1), &eddsa(), &dev);
        assert_eq!(
            verifier.verify(&listed_key_as_dev, at(NOW)),
            Err(Refusal::Issuer)
        );

        let open_list = Verifier::new(
            vec![signing_key(1).verifying_key()],
            Vec::new(),
            "speed-test".to_string(),
            Duration::from_secs(10),
        );
        assert_eq!(
            open_list.verify(&listed_key_as_dev, at(NOW)),
            Err(Refusal::Issuer)
        );
    }

    #[test]
    fn a_dev_key_alone_takes_only_dev_tokens() {
        let verifier = Verifier::new(
            Vec::new(),
            Vec::new(),
            "speed-test".to_string(),
            Duration::from_secs(10),
        )
        .with_dev_key(signing_key(5).verifying_key());
        let token = sign(&signing_key(1), &eddsa(), &claims());
        assert_eq!(verifier.verify(&token, at(NOW)), Err(Refusal::Signature));
    }
}
