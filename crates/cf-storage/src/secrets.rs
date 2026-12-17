//! Current-user Windows DPAPI. Never fall back to writing plaintext on error.
use crate::{Result, StorageError};
use base64::{engine::general_purpose::STANDARD, Engine};
use windows_sys::Win32::{
    Foundation::LocalFree,
    Security::Cryptography::{
        CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    },
};

const PREFIX: &str = "dpapi:v1:";

fn unavailable() -> StorageError {
    StorageError::Integrity(
        "stored environment could not be read or protected with this Windows account".into(),
    )
}

fn transform(data: &[u8], protect: bool) -> Result<Vec<u8>> {
    use std::ptr::{null, null_mut};
    let input = CRYPT_INTEGER_BLOB {
        cbData: data.len().try_into().map_err(|_| unavailable())?,
        pbData: data.as_ptr().cast_mut(),
    };
    let mut output = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: null_mut(),
    };
    // SAFETY: DPAPI reads the input synchronously. Its successful output is
    // a LocalAlloc buffer, copied before being released exactly once.
    unsafe {
        let ok = if protect {
            CryptProtectData(
                &input,
                null(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        } else {
            CryptUnprotectData(
                &input,
                null_mut(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        };
        if ok == 0 || output.pbData.is_null() {
            return Err(unavailable());
        }
        let bytes = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
        LocalFree(output.pbData.cast());
        Ok(bytes)
    }
}

pub fn protect(json: &str) -> Result<String> {
    Ok(format!(
        "{PREFIX}{}",
        STANDARD.encode(transform(json.as_bytes(), true)?)
    ))
}

pub fn unprotect(value: &str) -> Result<String> {
    let encoded = value.strip_prefix(PREFIX).ok_or_else(unavailable)?;
    let bytes = STANDARD.decode(encoded).map_err(|_| unavailable())?;
    String::from_utf8(transform(&bytes, false)?).map_err(|_| unavailable())
}

pub fn migrate(tx: &rusqlite::Transaction<'_>) -> Result<()> {
    let mut stmt = tx.prepare("SELECT id, env_json FROM contexts WHERE env_json IS NOT NULL")?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
    for row in rows {
        let (id, json) = row?;
        tx.execute(
            "UPDATE contexts SET env_json=?1 WHERE id=?2",
            [protect(&json)?, id],
        )?;
    }
    Ok(())
}
