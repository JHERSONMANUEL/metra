//! Secrets kept on this computer, readable only by the same Windows user (DPAPI): a hosted
//! server's credential and, if the user chooses, a remote sign-in (`remembered.rs`).

use crate::conexion::error::SessionError;

#[cfg(windows)]
fn transform(input: &[u8], encrypt: bool) -> Result<Vec<u8>, SessionError> {
    use windows_sys::Win32::{
        Foundation::LocalFree,
        Security::Cryptography::{CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData},
    };
    let data = CRYPT_INTEGER_BLOB { cbData: input.len().try_into().map_err(|_| t!("host.credential_too_large"))?, pbData: input.as_ptr().cast_mut() };
    let mut output = CRYPT_INTEGER_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
    // Current-user DPAPI. Neither machine scope nor interactive prompts are allowed.
    let ok = unsafe {
        if encrypt {
            CryptProtectData(&data, std::ptr::null(), std::ptr::null(), std::ptr::null(), std::ptr::null(), CRYPTPROTECT_UI_FORBIDDEN, &mut output)
        } else {
            CryptUnprotectData(&data, std::ptr::null_mut(), std::ptr::null(), std::ptr::null(), std::ptr::null(), CRYPTPROTECT_UI_FORBIDDEN, &mut output)
        }
    };
    if ok == 0 {
        return Err(t!("host.credential_failed").into());
    }
    let result = unsafe { std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec() };
    unsafe {
        // The plain secret is wiped before its buffer goes back to the heap, where it would stay
        // readable (a crash dump) until reused. Volatile: the compiler may not skip it.
        for at in 0..output.cbData as usize {
            std::ptr::write_volatile(output.pbData.add(at), 0);
        }
        LocalFree(output.pbData.cast());
    }
    Ok(result)
}

#[cfg(not(windows))]
fn transform(_: &[u8], _: bool) -> Result<Vec<u8>, SessionError> {
    Err(t!("host.vault_windows_only").into())
}

pub fn protect(value: &str) -> Result<Vec<u8>, SessionError> {
    transform(value.as_bytes(), true)
}
pub fn reveal(value: &[u8]) -> Result<String, SessionError> {
    String::from_utf8(transform(value, false)?).map_err(|_| t!("host.credential_invalid").into())
}

#[cfg(all(test, windows))]
mod tests {
    #[test]
    fn credential_is_protected_and_tampering_is_rejected() {
        let secret = "bix-private-test-credential";
        let mut protected = super::protect(secret).unwrap();
        assert!(!protected.windows(secret.len()).any(|part| part == secret.as_bytes()));
        assert_eq!(super::reveal(&protected).unwrap(), secret);
        protected[0] ^= 1;
        assert!(super::reveal(&protected).is_err());
    }
}
