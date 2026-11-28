//! Receipts are written only after a successful export. IPC accepts a receipt's
//! basename, never an arbitrary path to open/delete. Old or replaced files are not managed.
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Artifact {
    pub name: String,
    size: u64,
    modified_ns: u128,
    created_ns: Option<u128>,
}

fn is_link(m: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        m.file_attributes() & 0x400 != 0
    } // includes junctions
    #[cfg(not(windows))]
    {
        m.file_type().is_symlink()
    }
}

pub fn directory(source: &Path) -> Result<PathBuf, String> {
    let dir = source.parent().ok_or("录像目录无效。")?.join("集锦");
    match fs::symlink_metadata(&dir) {
        Ok(m) if !m.is_dir() || is_link(&m) => Err("集锦目录不是普通文件夹。".into()),
        Ok(_) => Ok(dir),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(dir),
        Err(e) => Err(e.to_string()),
    }
}

pub fn filename(source: &Path, index: u64) -> Result<String, String> {
    let stem = source
        .file_stem()
        .and_then(|s| s.to_str())
        .ok_or("录像文件名无效。")?;
    Ok(if index == 1 {
        format!("{stem}_集锦.mp4")
    } else {
        format!("{stem}_集锦 ({index}).mp4")
    })
}
fn expected_name(source: &Path, name: &str) -> bool {
    let index = name
        .strip_suffix(").mp4")
        .and_then(|s| s.rsplit_once(" ("))
        .and_then(|(_, n)| n.parse::<u64>().ok())
        .unwrap_or(1);
    index >= 1 && filename(source, index).is_ok_and(|n| n == name)
}
impl Artifact {
    pub fn capture(source: &Path, path: &Path) -> Result<Self, String> {
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or("无效的集锦文件名。")?;
        if path.parent() != Some(directory(source)?.as_path()) || !expected_name(source, name) {
            return Err("只能操作本程序导出的该局集锦。".into());
        }
        let m = fs::symlink_metadata(path).map_err(|_| "集锦已移动或不存在，请刷新。")?;
        if !m.is_file() || is_link(&m) {
            return Err("该文件不是导出时的 MP4。".into());
        }
        Ok(Self {
            name: name.to_owned(),
            size: m.len(),
            modified_ns: m
                .modified()
                .map_err(|e| e.to_string())?
                .duration_since(UNIX_EPOCH)
                .map_err(|e| e.to_string())?
                .as_nanos(),
            created_ns: m
                .created()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|t| t.as_nanos()),
        })
    }
    pub fn resolve(&self, source: &Path) -> Result<PathBuf, String> {
        if !expected_name(source, &self.name) {
            return Err("无效的集锦记录。".into());
        }
        let path = directory(source)?.join(&self.name);
        if Self::capture(source, &path)? != *self {
            return Err("集锦文件已被替换，为避免误操作请通过文件管理器查看。".into());
        }
        Ok(path)
    }
}

#[cfg(windows)]
pub fn open(path: &Path) -> Result<(), String> {
    use windows::{
        core::{w, HSTRING, PCWSTR},
        Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL},
    };
    // Use the OS file association, not a command shell (paths may contain spaces or '&').
    let path = HSTRING::from(path.as_os_str());
    let result = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            &path,
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    }
    .0 as isize;
    if result <= 32 {
        return Err(format!(
            "系统无法打开该项目（代码 {result}），请检查默认播放器或文件关联。"
        ));
    }
    Ok(())
}
#[cfg(not(windows))]
pub fn open(_: &Path) -> Result<(), String> {
    Err("仅支持 Windows。".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn manage_only_unmodified_completed_file() {
        let t = tempfile::tempdir().unwrap();
        let src = t.path().join("record20261123-210809.mp4");
        fs::write(&src, b"original").unwrap();
        let dir = directory(&src).unwrap();
        fs::create_dir(&dir).unwrap();
        let out = dir.join(filename(&src, 2).unwrap());
        fs::write(&out, b"clip").unwrap();
        let receipt = Artifact::capture(&src, &out).unwrap();
        assert_eq!(receipt.resolve(&src).unwrap(), out);
        assert!(Artifact::capture(&src, &src).is_err());
        let other = t.path().join("other.mp4");
        assert!(receipt.resolve(&other).is_err());
        for bad in [
            "../record20261123-210809.mp4",
            "record20261123-210809_集锦.exe",
            "record20261123-210809_集锦 (01).mp4",
        ] {
            assert!(Artifact {
                name: bad.into(),
                ..receipt.clone()
            }
            .resolve(&src)
            .is_err());
        }
        fs::write(&out, b"someone replaced the file").unwrap();
        assert!(receipt.resolve(&src).is_err());
        let current = Artifact::capture(&src, &out).unwrap();
        fs::remove_file(current.resolve(&src).unwrap()).unwrap();
        assert!(receipt.resolve(&src).is_err());
        assert_eq!(fs::read(src).unwrap(), b"original");
    }
}
