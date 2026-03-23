//! File operations: attributes, archive, crypto

use anyhow::{bail, Context, Result};
use std::{
    fs,
    io::{self, Read, Write},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

use crate::app::App;

// ── Unix attributes ──────────────────────────────────────────────────────────

pub fn toggle_readonly(app: &mut App) -> Result<()> {
    let entry = app.selected().context("No selection")?.clone();
    let mut perms = fs::metadata(&entry.path)?.permissions();
    perms.set_readonly(!entry.is_readonly);
    fs::set_permissions(&entry.path, perms)?;
    app.reload()?;
    app.set_status(&format!("ReadOnly → {}", !entry.is_readonly), false);
    Ok(())
}

pub fn toggle_executable(app: &mut App) -> Result<()> {
    let entry = app.selected().context("No selection")?.clone();
    let meta = fs::metadata(&entry.path)?;
    let mut perms = meta.permissions();
    let mode = perms.mode();
    if mode & 0o111 != 0 {
        // Remove execute bits
        perms.set_mode(mode & !0o111);
        fs::set_permissions(&entry.path, perms)?;
        app.set_status("Executable → No", false);
    } else {
        // Add execute for user (and group/other if readable)
        let mut new_mode = mode | 0o100;
        if mode & 0o040 != 0 { new_mode |= 0o010; }
        if mode & 0o004 != 0 { new_mode |= 0o001; }
        perms.set_mode(new_mode);
        fs::set_permissions(&entry.path, perms)?;
        app.set_status("Executable → Yes", false);
    }
    app.reload()?;
    Ok(())
}

// ── Archive ──────────────────────────────────────────────────────────────────

#[derive(Clone, Debug)]
pub enum ArchiveFmt {
    Zip,
    TarGz,
}

/// Compress selected file/directory into `out_name` placed in current_dir.
pub fn compress_selected(app: &mut App, out_name: &str) -> Result<()> {
    let entry = app.selected().context("No selection")?.clone();
    let fmt = app.archive_fmt.clone().context("No archive format")?;
    let out = app.current_dir.join(out_name);

    match fmt {
        ArchiveFmt::Zip => zip_path(&entry.path, &out)?,
        ArchiveFmt::TarGz => targz_path(&entry.path, &out)?,
    }

    app.reload()?;
    app.set_status(&format!("Compressed → {}", out_name), false);
    Ok(())
}

fn zip_path(src: &Path, dst: &Path) -> Result<()> {
    use zip::{write::FileOptions, ZipWriter};
    let file = fs::File::create(dst)?;
    let mut zip = ZipWriter::new(file);
    let options =
        FileOptions::default().compression_method(zip::CompressionMethod::Deflated);

    if src.is_dir() {
        add_dir_to_zip(&mut zip, src, src, options)?;
    } else {
        let name = src.file_name().unwrap().to_string_lossy();
        zip.start_file(name.as_ref(), options)?;
        let mut f = fs::File::open(src)?;
        io::copy(&mut f, &mut zip)?;
    }
    zip.finish()?;
    Ok(())
}

fn add_dir_to_zip<W: Write + io::Seek>(
    zip: &mut zip::ZipWriter<W>,
    base: &Path,
    dir: &Path,
    options: zip::write::FileOptions,
) -> Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let rel = path
            .strip_prefix(base)?
            .to_string_lossy()
            .replace('\\', "/");
        if path.is_dir() {
            zip.add_directory(&rel, options)?;
            add_dir_to_zip(zip, base, &path, options)?;
        } else {
            zip.start_file(&rel, options)?;
            let mut f = fs::File::open(&path)?;
            io::copy(&mut f, zip)?;
        }
    }
    Ok(())
}

fn targz_path(src: &Path, dst: &Path) -> Result<()> {
    use flate2::{write::GzEncoder, Compression};
    use tar::Builder;

    let file = fs::File::create(dst)?;
    let enc = GzEncoder::new(file, Compression::default());
    let mut ar = Builder::new(enc);

    if src.is_dir() {
        let dir_name = src.file_name().unwrap().to_string_lossy().to_string();
        ar.append_dir_all(&dir_name, src)?;
    } else {
        ar.append_file(src.file_name().unwrap(), &mut fs::File::open(src)?)?;
    }
    ar.finish()?;
    Ok(())
}

/// Extract the selected archive into the current directory.
pub fn extract_selected(app: &mut App) -> Result<()> {
    let entry = app.selected().context("No selection")?.clone();
    let name = &entry.name;

    if name.ends_with(".zip") {
        extract_zip(&entry.path, &app.current_dir)?;
    } else if name.ends_with(".tar.gz") || name.ends_with(".tgz") {
        extract_targz(&entry.path, &app.current_dir)?;
    } else {
        bail!(
            "Cannot extract '{}' — unsupported format (zip / tar.gz supported)",
            name
        );
    }

    app.reload()?;
    app.set_status(&format!("Extracted: {}", name), false);
    Ok(())
}

fn extract_zip(src: &Path, out_dir: &Path) -> Result<()> {
    use zip::ZipArchive;
    let file = fs::File::open(src)?;
    let mut archive = ZipArchive::new(file)?;
    for i in 0..archive.len() {
        let mut zf = archive.by_index(i)?;
        let outpath = out_dir.join(zf.mangled_name());
        if zf.is_dir() {
            fs::create_dir_all(&outpath)?;
        } else {
            if let Some(p) = outpath.parent() {
                fs::create_dir_all(p)?;
            }
            let mut outfile = fs::File::create(&outpath)?;
            io::copy(&mut zf, &mut outfile)?;
        }
    }
    Ok(())
}

fn extract_targz(src: &Path, out_dir: &Path) -> Result<()> {
    use flate2::read::GzDecoder;
    use tar::Archive;
    let file = fs::File::open(src)?;
    let gz = GzDecoder::new(file);
    let mut archive = Archive::new(gz);
    archive.unpack(out_dir)?;
    Ok(())
}

// ── Crypto (AES-256-CBC + PBKDF2) ───────────────────────────────────────────
//
// File format for .enc:
//   [16 bytes salt][16 bytes IV][ciphertext padded to 16-byte blocks]

const SALT_LEN: usize = 16;
const IV_LEN: usize = 16;
const KEY_LEN: usize = 32; // AES-256
const PBKDF2_ITERS: u32 = 100_000;

fn derive_key(password: &str, salt: &[u8]) -> [u8; KEY_LEN] {
    use pbkdf2::pbkdf2_hmac;
    use sha2::Sha256;
    let mut key = [0u8; KEY_LEN];
    pbkdf2_hmac::<Sha256>(password.as_bytes(), salt, PBKDF2_ITERS, &mut key);
    key
}

pub fn run_crypto(app: &mut App, password: &str) -> Result<()> {
    if password.is_empty() {
        bail!("Password cannot be empty");
    }
    let entry = app.selected().context("No selection")?.clone();

    if app.crypto_encrypt {
        encrypt_file(app, &entry.path, password)?;
    } else {
        decrypt_file(app, &entry.path, password)?;
    }
    Ok(())
}

fn encrypt_file(app: &mut App, src: &Path, password: &str) -> Result<()> {
    use aes::Aes256;
    use cbc::cipher::{block_padding::Pkcs7, BlockEncryptMut, KeyIvInit};
    use cbc::Encryptor;
    use rand::RngCore;

    let plaintext = fs::read(src)?;

    let mut salt = [0u8; SALT_LEN];
    let mut iv = [0u8; IV_LEN];
    rand::thread_rng().fill_bytes(&mut salt);
    rand::thread_rng().fill_bytes(&mut iv);

    let key = derive_key(password, &salt);
    let enc = Encryptor::<Aes256>::new_from_slices(&key, &iv)
        .map_err(|e| anyhow::anyhow!("Cipher init: {}", e))?;
    let ciphertext = enc.encrypt_padded_vec_mut::<Pkcs7>(&plaintext);

    let out_name = format!("{}.enc", src.file_name().unwrap().to_string_lossy());
    let out_path = src.parent().unwrap().join(&out_name);
    let mut out = fs::File::create(&out_path)?;
    out.write_all(&salt)?;
    out.write_all(&iv)?;
    out.write_all(&ciphertext)?;

    app.reload()?;
    app.set_status(&format!("Encrypted → {}", out_name), false);
    Ok(())
}

fn decrypt_file(app: &mut App, src: &Path, password: &str) -> Result<()> {
    use aes::Aes256;
    use cbc::cipher::{block_padding::Pkcs7, BlockDecryptMut, KeyIvInit};
    use cbc::Decryptor;

    let data = fs::read(src)?;
    if data.len() < SALT_LEN + IV_LEN + 16 {
        bail!("File too short to be a valid .enc file");
    }

    let (salt, rest) = data.split_at(SALT_LEN);
    let (iv, ciphertext) = rest.split_at(IV_LEN);
    let key = derive_key(password, salt);

    let dec = Decryptor::<Aes256>::new_from_slices(&key, iv)
        .map_err(|e| anyhow::anyhow!("Cipher init: {}", e))?;
    let plaintext = dec
        .decrypt_padded_vec_mut::<Pkcs7>(ciphertext)
        .map_err(|_| anyhow::anyhow!("Decryption failed — wrong password?"))?;

    let src_name = src.file_name().unwrap().to_string_lossy();
    let out_name = if src_name.ends_with(".enc") {
        src_name[..src_name.len() - 4].to_string()
    } else {
        format!("{}.dec", src_name)
    };
    let out_path = src.parent().unwrap().join(&out_name);
    fs::write(&out_path, &plaintext)?;

    app.reload()?;
    app.set_status(&format!("Decrypted → {}", out_name), false);
    Ok(())
}
