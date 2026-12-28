//! A run folder as one .zip, for the operator to email to the project.

/// Where operators email their runs. A run leaves out the bytes of the settings file it didn't
/// change and the settings of the banks it didn't map, but holds the bytes it did change, the
/// mapped bank's settings and a keyed code for the camera, so it goes to a private inbox, never a
/// public issue. `release.sh` refuses to build a release while this is `None`; a build without one
/// tells the operator to ask whoever gave them the program.
pub const SEND_TO: Option<&str> = None;

/// How the operator's own words name where a run goes: the address, or whoever gave them the program.
pub fn send_to_text() -> String {
    match SEND_TO {
        Some(address) => address.to_owned(),
        None => "whoever gave you this program".to_owned(),
    }
}

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use zip::CompressionMethod;
use zip::write::{SimpleFileOptions, ZipWriter};

/// Zips `folder` into `<folder>.zip` beside it and returns that path. The entries keep the folder's
/// name as their top level, so unzipping gives the folder back. An older zip of the same folder is
/// replaced. The zip is written under another name and renamed when complete, so a failure never
/// leaves a partial zip where the operator would pick it up.
pub fn zip_folder(folder: &Path) -> io::Result<PathBuf> {
    let name = folder.file_name().and_then(|name| name.to_str()).ok_or_else(|| invalid("the folder has no name"))?;
    let zip = folder.with_file_name(format!("{name}.zip"));
    let partial = folder.with_file_name(format!("{name}.zip.part"));
    let written = write_zip(folder, name, &partial).and_then(|()| fs::rename(&partial, &zip));
    if written.is_err() {
        let _ = fs::remove_file(&partial);
    }
    written.map(|()| zip)
}

fn write_zip(folder: &Path, name: &str, to: &Path) -> io::Result<()> {
    let mut writer = ZipWriter::new(File::create(to)?);
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    for file in files_under(folder)? {
        let relative = file.strip_prefix(folder).map_err(|_| invalid("a file outside the folder"))?;
        let parts: Vec<&str> = relative
            .iter()
            .map(|part| part.to_str().ok_or_else(|| invalid("a file name")))
            .collect::<Result<_, _>>()?;
        writer.start_file(format!("{name}/{}", parts.join("/")), options).map_err(io::Error::other)?;
        writer.write_all(&fs::read(&file)?)?;
    }
    writer.finish().map_err(io::Error::other)?.sync_all()
}

/// Every file under `folder`, in name order so the zip is the same each time.
fn files_under(folder: &Path) -> io::Result<Vec<PathBuf>> {
    let mut entries: Vec<PathBuf> =
        fs::read_dir(folder)?.map(|entry| entry.map(|entry| entry.path())).collect::<Result<_, _>>()?;
    entries.sort();
    let mut files = Vec::new();
    for entry in entries {
        if entry.is_dir() {
            files.extend(files_under(&entry)?);
        } else {
            files.push(entry);
        }
    }
    Ok(files)
}

fn invalid(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, format!("couldn't zip {what}"))
}

#[cfg(test)]
mod tests {
    use std::io::Read;

    use super::*;

    #[test]
    fn zips_the_folder_beside_itself_and_replaces_an_older_zip() {
        let root = std::env::temp_dir().join(format!("desktop-mapper-send-{}", std::process::id()));
        let folder = root.join("map-X-T50-1.32-run");
        fs::create_dir_all(folder.join("raw")).unwrap();
        fs::write(folder.join("steps.json"), b"{}").unwrap();
        fs::write(folder.join("raw").join("0000.bin"), [7u8; 300]).unwrap();
        fs::write(root.join("map-X-T50-1.32-run.zip"), b"an older zip").unwrap();

        let zip = zip_folder(&folder).unwrap();

        assert_eq!(zip, root.join("map-X-T50-1.32-run.zip"));
        assert!(!root.join("map-X-T50-1.32-run.zip.part").exists());
        let mut archive = zip::ZipArchive::new(File::open(&zip).unwrap()).unwrap();
        let names: Vec<String> = archive.file_names().map(|name| name.unwrap().into_owned()).collect();
        let mut sorted = names.clone();
        sorted.sort();
        assert_eq!(sorted, ["map-X-T50-1.32-run/raw/0000.bin", "map-X-T50-1.32-run/steps.json"]);
        let mut bytes = Vec::new();
        archive.by_name("map-X-T50-1.32-run/raw/0000.bin").unwrap().read_to_end(&mut bytes).unwrap();
        assert_eq!(bytes, [7u8; 300]);
        fs::remove_dir_all(&root).unwrap();
    }
}
