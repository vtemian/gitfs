//! The extension sees virtual paths and opaque handles only. Swift's Data
//! encoding also preserves filenames which are not valid UTF-8.
use crate::fs::{Filesystem, errno};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{ffi::OsStr, io, os::unix::ffi::OsStrExt, path::Path};

#[derive(Deserialize)]
#[serde(try_from = "String")]
pub(super) struct Bytes(Vec<u8>);

impl TryFrom<String> for Bytes {
    type Error = base64::DecodeError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        STANDARD.decode(value).map(Self)
    }
}

impl Bytes {
    fn path(&self) -> &Path {
        Path::new(OsStr::from_bytes(&self.0))
    }
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "lowercase")]
pub(super) enum Request {
    Stat {
        path: Bytes,
        handle: Option<u64>,
    },
    Space,
    List {
        path: Bytes,
    },
    Readlink {
        path: Bytes,
    },
    Open {
        path: Bytes,
        writable: bool,
        inode: Option<u64>,
    },
    Read {
        handle: u64,
        offset: u64,
        length: usize,
    },
    Close {
        handle: u64,
    },
    Flush {
        handle: u64,
    },
    Write {
        handle: u64,
        offset: u64,
        data: Bytes,
    },
    Create {
        path: Bytes,
        mode: u32,
        #[serde(default)]
        keep_open: bool,
    },
    Mkdir {
        path: Bytes,
        mode: u32,
    },
    Unlink {
        path: Bytes,
    },
    Rmdir {
        path: Bytes,
    },
    Rename {
        path: Bytes,
        destination: Bytes,
    },
    Link {
        path: Bytes,
        destination: Bytes,
    },
    Symlink {
        path: Bytes,
        target: Bytes,
    },
    Chmod {
        path: Bytes,
        mode: u32,
    },
    Chown {
        path: Bytes,
        uid: u32,
        gid: u32,
    },
    Times {
        path: Bytes,
        access: [i64; 2],
        modified: [i64; 2],
    },
    Truncate {
        path: Bytes,
        size: u64,
        handle: Option<u64>,
        inode: Option<u64>,
    },
}

fn time([tv_sec, tv_nsec]: [i64; 2]) -> libc::timespec {
    libc::timespec { tv_sec, tv_nsec }
}

impl Request {
    pub(super) fn run(&self, fs: &mut Filesystem) -> io::Result<Value> {
        use Request::*;
        // Lookup and open are separate FSKit callbacks. Check the original
        // inode under the same lock as open/truncate, including on LFS retry.
        // Older extensions omit it and virtual snapshots have no inode.
        if let Open { path, inode, .. }
        | Truncate {
            path,
            inode,
            handle: None,
            ..
        } = self
            && let Some(expected) = *inode
            && expected != 0
            && fs.stat(path.path())?.st_ino != expected
        {
            return Err(errno(libc::ESTALE));
        }
        match self {
            Stat { path, handle } => {
                let s = if let Some(id) = handle {
                    fs.open_file_stat(*id)?.ok_or_else(|| errno(libc::ESTALE))?
                } else {
                    fs.stat(path.path())?
                };
                return Ok(json!({
                    "inode": s.st_ino, "mode": s.st_mode, "uid": s.st_uid, "gid": s.st_gid, "links": s.st_nlink,
                    "size": s.st_size, "allocated": s.st_blocks * 512,
                    "access": [s.st_atime, s.st_atime_nsec],
                    "modified": [s.st_mtime, s.st_mtime_nsec],
                    "changed": [s.st_ctime, s.st_ctime_nsec],
                    "created": [s.st_birthtime, s.st_birthtime_nsec],
                }));
            }
            Space => {
                let s = nix::sys::statvfs::statvfs(&fs.root)?;
                return Ok(json!({
                    "blockSize": s.fragment_size(), "blocks": s.blocks(),
                    "free": s.blocks_free(), "available": s.blocks_available(),
                    "files": s.files(), "freeFiles": s.files_free(),
                }));
            }
            List { path } => {
                let names = fs.list(path.path())?;
                return Ok(Value::Array(
                    names
                        .iter()
                        .map(|n| Value::String(STANDARD.encode(n.as_bytes())))
                        .collect(),
                ));
            }
            Readlink { path } => {
                return Ok(json!(
                    STANDARD.encode(fs.readlink(path.path())?.as_os_str().as_bytes())
                ));
            }
            Read {
                handle,
                offset,
                length,
            } => {
                if *length > 1024 * 1024 {
                    return Err(errno(libc::EINVAL));
                }
                let mut data = vec![0; *length];
                let count = fs.read(*handle, &mut data, *offset)?;
                return Ok(json!(STANDARD.encode(&data[..count])));
            }
            Open {
                path,
                writable: false,
                ..
            } => return Ok(json!(fs.open(path.path(), libc::O_RDONLY, None)?)),
            Close { handle } => fs.release(*handle)?,
            Flush { handle } => fs.flush(*handle, false, false)?,
            _ if fs.config.read_only() => return Err(errno(libc::EROFS)),
            Open {
                path,
                writable: true,
                ..
            } => return Ok(json!(fs.open(path.path(), libc::O_RDWR, None)?)),
            Write {
                handle,
                offset,
                data,
            } => return Ok(json!(fs.write(*handle, &data.0, *offset)?)),
            Create {
                path,
                mode,
                keep_open,
            } => {
                let id = fs.open(path.path(), libc::O_RDWR, Some(*mode))?;
                if *keep_open {
                    return Ok(json!(id));
                }
                fs.release(id)?;
            }
            Mkdir { path, mode } => fs.mkdir(path.path(), *mode)?,
            Unlink { path } => fs.unlink(path.path())?,
            Rmdir { path } => fs.rmdir(path.path())?,
            Rename { path, destination } => fs.rename(path.path(), destination.path())?,
            Link { path, destination } => fs.link(path.path(), destination.path())?,
            Symlink { path, target } => fs.symlink(target.path(), path.path())?,
            Chmod { path, mode } => fs.chmod(path.path(), *mode)?,
            Chown { path, uid, gid } => fs.chown(path.path(), *uid, *gid)?,
            Times {
                path,
                access,
                modified,
            } => fs.utimens(path.path(), [time(*access), time(*modified)])?,
            Truncate {
                path, size, handle, ..
            } => fs.truncate(path.path(), *size, *handle)?,
        }
        Ok(json!(true))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::fixture;

    fn run(fs: &mut Filesystem, request: Value) -> io::Result<Value> {
        serde_json::from_value::<Request>(request).unwrap().run(fs)
    }

    #[test]
    fn checkout_between_lookup_and_open_requires_a_fresh_item() {
        let mut f = fixture("");
        let fs = &mut f.fs;
        let path = STANDARD.encode("/current/file");
        let stat = json!({"op":"stat","path":path});
        let old = run(fs, stat.clone()).unwrap()["inode"].clone();
        let remote = git2::Repository::open(&fs.config.remote).unwrap();
        crate::tests::upstream(&remote, &[("file", Some(b"longer replacement\n"))]);
        let tip = crate::repository::fetch(&fs.repo, &fs.config).unwrap();
        fs.integrate(tip).unwrap();
        for request in [
            json!({"op":"open","path":path,"writable":false,"inode":old}),
            json!({"op":"open","path":path,"writable":true,"inode":old}),
            json!({"op":"truncate","path":path,"size":0,"inode":old}),
        ] {
            assert_eq!(
                run(fs, request).unwrap_err().raw_os_error(),
                Some(libc::ESTALE)
            );
        }
        let new = run(fs, stat).unwrap();
        assert_ne!(old, new["inode"]);
        let h = run(
            fs,
            json!({"op":"open","path":path,"writable":false,"inode":new["inode"]}),
        )
        .unwrap();
        let data = run(fs, json!({"op":"read","handle":h,"length":512,"offset":0})).unwrap();
        assert_eq!(data, STANDARD.encode(b"longer replacement\n"));
        run(fs, json!({"op":"close","handle":h})).unwrap();
    }

    #[test]
    fn local_lfs_replacements_keep_the_same_fskit_item() {
        let mut f = fixture("lfs_size_threshold=0");
        let fs = &mut f.fs;
        let path = STANDARD.encode("/current/file");
        let stat = json!({"op":"stat","path":path});
        let old = run(fs, stat.clone()).unwrap()["inode"].clone();
        let attrs = Path::new("/current/.gitattributes");
        let attr = fs.open(attrs, libc::O_RDWR, Some(0o644)).unwrap();
        fs.write(attr, b"file filter=lfs -text\n", 0).unwrap();
        fs.release(attr).unwrap();
        let open = json!({"op":"open","path":path,"writable":true,"inode":old});
        let h = run(fs, open.clone()).unwrap();
        run(
            fs,
            json!({"op":"write","handle":h,"offset":0,"data":STANDARD.encode(b"X")}),
        )
        .unwrap();
        run(fs, json!({"op":"close","handle":h})).unwrap();
        fs.commit().unwrap();
        assert_eq!(run(fs, stat.clone()).unwrap()["inode"], old);
        let h = run(fs, open).unwrap();
        run(fs, json!({"op":"close","handle":h})).unwrap();
        assert_eq!(run(fs, stat.clone()).unwrap()["inode"], old);
        fs.commit().unwrap();
        run(
            fs,
            json!({"op":"truncate","path":path,"size":3,"inode":old}),
        )
        .unwrap();
        fs.commit().unwrap();
        assert_eq!(run(fs, stat).unwrap()["inode"], old);
        let read = json!({"op":"open","path":path,"writable":false,"inode":old});
        let h = run(fs, read).unwrap();
        let data = run(fs, json!({"op":"read","handle":h,"length":512,"offset":0})).unwrap();
        assert_eq!(data, STANDARD.encode(b"Xri"));
        run(fs, json!({"op":"close","handle":h})).unwrap();
    }

    #[test]
    fn native_operations_preserve_bytes_and_publish_working_files() {
        let mut f = fixture("");
        // APFS rejects invalid UTF-8 on create, but history entries may still
        // contain it, so exercise the wire encoding independently of APFS.
        let raw = b"/history/\xff";
        assert_eq!(
            Bytes::try_from(STANDARD.encode(raw))
                .unwrap()
                .path()
                .as_os_str()
                .as_bytes(),
            raw
        );
        let path = STANDARD.encode("/current/mémoire.md");
        let fs = &mut f.fs;
        run(fs, json!({"op":"create", "mode":420, "path":path})).unwrap();
        let h = run(fs, json!({"op":"open", "path":path, "writable":true})).unwrap();
        let data = STANDARD.encode([1, 0, 255]);
        assert_eq!(
            run(fs, json!({"op":"write","handle":h,"data":data,"offset":0})).unwrap(),
            3
        );
        assert_eq!(
            run(fs, json!({"op":"read","handle":h,"length":10,"offset":0})).unwrap(),
            data
        );
        run(fs, json!({"op":"close","handle":h})).unwrap();
        fs.commit().unwrap();
        assert_eq!(
            run(fs, json!({"op":"stat","path":path})).unwrap()["size"],
            3
        );
    }

    #[test]
    fn reject_forbidden_paths_and_read_only_writes() {
        for (options, path) in [
            ("", "/history/x"),
            ("", "/current/../escape"),
            ("", "/current/.git/config"),
            ("ro", "/current/new"),
        ] {
            let mut f = fixture(options);
            let result = run(
                &mut f.fs,
                json!({"op":"create","mode":420,"path":STANDARD.encode(path)}),
            );
            assert!(result.is_err(), "{path}");
        }
    }
}
