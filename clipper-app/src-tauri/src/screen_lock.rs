use argon2::{Algorithm, Argon2, Params, Version};
use rand::Rng;

const ARGON2_MEMORY_COST: u32 = 65536; // 64 MiB in KiB
const ARGON2_TIME_COST: u32 = 3;
const ARGON2_PARALLELISM: u32 = 4;
const HASH_OUTPUT_LEN: usize = 32;
const SALT_LEN: usize = 16;

/// Validates that a screen lock PIN is 4 to 8 ASCII digits.
pub fn validate_pin(pin: &str) -> std::result::Result<(), String> {
    if !(4..=8).contains(&pin.len()) || !pin.chars().all(|c| c.is_ascii_digit()) {
        return Err("PIN must be 4-8 digits".to_string());
    }
    Ok(())
}

fn derive_pin_hash(pin: &str, salt: &[u8]) -> std::result::Result<[u8; HASH_OUTPUT_LEN], String> {
    let params = Params::new(
        ARGON2_MEMORY_COST,
        ARGON2_TIME_COST,
        ARGON2_PARALLELISM,
        Some(HASH_OUTPUT_LEN),
    )
    .map_err(|e| format!("Invalid Argon2 parameters: {}", e))?;

    let argon2 = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    let mut key = [0u8; HASH_OUTPUT_LEN];
    argon2
        .hash_password_into(pin.as_bytes(), salt, &mut key)
        .map_err(|e| format!("Failed to hash PIN: {}", e))?;
    Ok(key)
}

/// Validates and hashes a screen lock PIN with Argon2id and a random 16-byte salt.
/// Returns `"<salt_hex>:<hash_hex>"`.
pub fn hash_pin(pin: &str) -> std::result::Result<String, String> {
    validate_pin(pin)?;
    let mut salt = [0u8; SALT_LEN];
    rand::rng().fill_bytes(&mut salt);
    let key = derive_pin_hash(pin, &salt)?;
    Ok(format!("{}:{}", hex::encode(salt), hex::encode(key)))
}

/// Verifies a screen lock PIN against a stored `"<salt_hex>:<hash_hex>"` string
/// using constant-time comparison.
pub fn verify_pin(pin: &str, stored: &str) -> bool {
    let Some((salt_hex, hash_hex)) = stored.split_once(':') else {
        return false;
    };
    let Ok(salt) = hex::decode(salt_hex) else {
        return false;
    };
    let Ok(expected) = hex::decode(hash_hex) else {
        return false;
    };
    if salt.len() != SALT_LEN || expected.len() != HASH_OUTPUT_LEN {
        return false;
    }
    let Ok(actual) = derive_pin_hash(pin, &salt) else {
        return false;
    };

    let mut diff = 0u8;
    for (a, b) in actual.iter().zip(expected.iter()) {
        diff |= a ^ b;
    }
    diff == 0
}

#[cfg(target_os = "macos")]
#[link(name = "LocalAuthentication", kind = "framework")]
extern "C" {}

#[cfg(target_os = "macos")]
pub fn is_biometric_available() -> bool {
    use objc2::msg_send;
    use objc2::rc::Retained;
    use objc2::runtime::{AnyClass, AnyObject, Bool};

    let Some(cls) = AnyClass::get(c"LAContext") else {
        return false;
    };
    unsafe {
        let ctx: Retained<AnyObject> = msg_send![cls, new];
        // LAPolicyDeviceOwnerAuthenticationWithBiometrics = 1
        let ok: Bool = msg_send![
            &*ctx,
            canEvaluatePolicy: 1i64,
            error: std::ptr::null_mut::<*mut AnyObject>()
        ];
        ok.as_bool()
    }
}

#[cfg(target_os = "macos")]
pub async fn authenticate_biometric(reason: &str) -> std::result::Result<(), String> {
    use block2::RcBlock;
    use objc2::msg_send;
    use objc2::rc::Retained;
    use objc2::runtime::{AnyClass, AnyObject, Bool};
    use objc2_foundation::NSString;
    use std::sync::{Arc, Mutex};

    let (tx, rx) = tokio::sync::oneshot::channel();
    {
        let Some(cls) = AnyClass::get(c"LAContext") else {
            return Err("LocalAuthentication framework unavailable".to_string());
        };
        let tx_slot = Arc::new(Mutex::new(Some(tx)));
        let block = RcBlock::new(move |success: Bool, err: *mut AnyObject| {
            let result = if success.as_bool() {
                Ok(())
            } else {
                let msg = if !err.is_null() {
                    unsafe {
                        let desc: Option<Retained<NSString>> =
                            msg_send![err, localizedDescription];
                        desc.map(|s| s.to_string())
                            .unwrap_or_else(|| "Biometric authentication failed".to_string())
                    }
                } else {
                    "Biometric authentication failed".to_string()
                };
                Err(msg)
            };
            if let Some(sender) = tx_slot.lock().unwrap().take() {
                let _ = sender.send(result);
            }
        });
        let reason_ns = NSString::from_str(reason);
        unsafe {
            let ctx: Retained<AnyObject> = msg_send![cls, new];
            // LAPolicyDeviceOwnerAuthentication = 2 (Touch ID with macOS password fallback)
            let _: () = msg_send![
                &*ctx,
                evaluatePolicy: 2i64,
                localizedReason: &*reason_ns,
                reply: &*block
            ];
        }
    }
    rx.await
        .map_err(|_| "Biometric authentication was cancelled".to_string())?
}

#[cfg(target_os = "windows")]
pub fn is_biometric_available() -> bool {
    use windows::Security::Credentials::UI::{UserConsentVerifier, UserConsentVerifierAvailability};

    UserConsentVerifier::CheckAvailabilityAsync()
        .and_then(|op| op.join())
        .is_ok_and(|avail| avail == UserConsentVerifierAvailability::Available)
}

#[cfg(target_os = "windows")]
pub async fn authenticate_biometric(reason: &str) -> std::result::Result<(), String> {
    use windows::core::HSTRING;
    use windows::Security::Credentials::UI::{UserConsentVerificationResult, UserConsentVerifier};

    let msg = reason.to_string();
    tokio::task::spawn_blocking(move || -> std::result::Result<(), String> {
        let status = UserConsentVerifier::RequestVerificationAsync(&HSTRING::from(msg.as_str()))
            .and_then(|op| op.join())
            .map_err(|e| format!("Windows Hello failed: {}", e))?;
        match status {
            UserConsentVerificationResult::Verified => Ok(()),
            UserConsentVerificationResult::Canceled => Err("Authentication cancelled".into()),
            UserConsentVerificationResult::DeviceNotPresent
            | UserConsentVerificationResult::NotConfiguredForUser => {
                Err("Windows Hello is not configured on this device".into())
            }
            UserConsentVerificationResult::DisabledByPolicy => {
                Err("Windows Hello is disabled by system policy".into())
            }
            UserConsentVerificationResult::DeviceBusy => Err("Windows Hello device is busy".into()),
            UserConsentVerificationResult::RetriesExhausted => {
                Err("Too many failed Windows Hello attempts".into())
            }
            _ => Err("Windows Hello authentication failed".into()),
        }
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(target_os = "android")]
pub fn is_biometric_available() -> bool {
    crate::android_bridge::is_biometric_available()
}

#[cfg(target_os = "android")]
pub async fn authenticate_biometric(reason: &str) -> std::result::Result<(), String> {
    crate::android_bridge::authenticate_biometric(reason).await
}

#[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "android")))]
pub fn is_biometric_available() -> bool {
    false
}

#[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "android")))]
pub async fn authenticate_biometric(_reason: &str) -> std::result::Result<(), String> {
    Err("Biometric authentication is not supported on this platform".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_pin_accepts_4_to_8_digits() {
        assert!(validate_pin("1234").is_ok());
        assert!(validate_pin("000000").is_ok());
        assert!(validate_pin("12345678").is_ok());
    }

    #[test]
    fn validate_pin_rejects_invalid_inputs() {
        assert!(validate_pin("").is_err());
        assert!(validate_pin("123").is_err());
        assert!(validate_pin("123456789").is_err());
        assert!(validate_pin("12a4").is_err());
        assert!(validate_pin("12 4").is_err());
    }

    #[test]
    fn hash_and_verify_pin_roundtrip() {
        let hash = hash_pin("2580").expect("hash valid pin");
        assert!(verify_pin("2580", &hash));
        assert!(!verify_pin("2581", &hash));
        assert!(!verify_pin("", &hash));
    }

    #[test]
    fn verify_pin_rejects_malformed_hashes() {
        assert!(!verify_pin("1234", ""));
        assert!(!verify_pin("1234", "nocolon"));
        assert!(!verify_pin("1234", "zzzz:1234"));
        assert!(!verify_pin("1234", "0011:2233"));
        assert!(!verify_pin(
            "1234",
            &format!("{}:{}", "aa".repeat(16), "bb".repeat(31))
        ));
    }
}
