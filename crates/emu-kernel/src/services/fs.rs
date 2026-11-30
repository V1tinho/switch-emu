//! `fsp-srv` — sistema de arquivos. O cartão SD é uma pasta do computador
//! (`Process::sdmc_root`).
//!
//! Comandos e argumentos conforme o cliente da libnx (`services/fs.c`).
//! Códigos de erro e o formato de `DirectoryEntry` portados do Eden
//! (GPL-3.0-or-later): `src/core/file_sys/errors.h`, `fs_directory.h` e as
//! regras de modo de abertura de `fs_file.h`.
//!
//! Segurança: todo caminho é normalizado e nunca sai da raiz do SD (`..`
//! além da raiz é recusado).

use std::fs;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use super::{Call, Outcome, Service, make_result};
use crate::Process;

const MODULE_FS: u32 = 2;
pub const RESULT_PATH_NOT_FOUND: u32 = make_result(MODULE_FS, 1);
pub const RESULT_PATH_ALREADY_EXISTS: u32 = make_result(MODULE_FS, 2);
pub const RESULT_SD_CARD_NO_DEVICE: u32 = make_result(MODULE_FS, 2001);
pub const RESULT_OUT_OF_RANGE: u32 = make_result(MODULE_FS, 3005);
pub const RESULT_INVALID_PATH: u32 = make_result(MODULE_FS, 6002);
pub const RESULT_INVALID_OFFSET: u32 = make_result(MODULE_FS, 6061);
pub const RESULT_INVALID_OPEN_MODE: u32 = make_result(MODULE_FS, 6072);
pub const RESULT_EXTENSION_WITHOUT_APPEND: u32 = make_result(MODULE_FS, 6201);
pub const RESULT_PERMISSION_DENIED: u32 = make_result(MODULE_FS, 6400);

const OPEN_READ: u32 = 1;
const OPEN_WRITE: u32 = 2;
const OPEN_APPEND: u32 = 4;
const DIR_ENTRY_SIZE: usize = 0x310;
const MAX_PATH: usize = 0x301;

/// IFileSystemProxy.
#[derive(Default)]
pub struct FileSystemProxy;

impl Service for FileSystemProxy {
    fn name(&self) -> &str {
        "fsp-srv"
    }

    fn call(&mut self, k: &mut Process, c: &mut Call) -> Outcome {
        match c.req.command_id {
            // SetCurrentProcess(pid)
            1 => {}
            // OpenSdCardFileSystem -> IFileSystem
            18 => match &k.sdmc_root {
                Some(root) => {
                    let _ = fs::create_dir_all(root);
                    k.log
                        .push(format!("fsp-srv: cartão SD em {}", root.display()));
                    c.new_objects
                        .push(Box::new(FileSystem { root: root.clone() }));
                }
                None => return c.result(RESULT_SD_CARD_NO_DEVICE),
            },
            // DisableAutoSaveDataCreation, OutputAccessLogToSdCard
            1003 | 1006 => {}
            // GetGlobalAccessLogMode -> u32
            1005 => c.resp.push_u32(0),
            _ => return c.unimplemented("fsp-srv"),
        }
        Outcome::Reply
    }
}

/// Normaliza um caminho do Switch ("/a/./b/../c") para componentes, sem sair da raiz.
pub fn normalize(path: &str) -> Option<Vec<String>> {
    if !path.starts_with('/') {
        return None;
    }
    let mut parts: Vec<String> = Vec::new();
    for comp in path.split('/') {
        match comp {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            c if c.contains('\\') || c.contains(':') => return None,
            c => parts.push(c.to_string()),
        }
    }
    Some(parts)
}

struct FileSystem {
    root: PathBuf,
}

impl FileSystem {
    fn read_path(k: &mut Process, c: &Call, index: usize) -> Result<PathBuf, u32> {
        let Some(desc) = c.req.send_statics.get(index) else {
            return Err(RESULT_INVALID_PATH);
        };
        let s = k.read_c_string(desc.address, (desc.size as usize).min(MAX_PATH));
        normalize(&s)
            .map(|p| p.iter().collect())
            .ok_or(RESULT_INVALID_PATH)
    }

    fn host(&self, rel: &Path) -> PathBuf {
        self.root.join(rel)
    }

    fn command(&self, k: &mut Process, c: &mut Call) -> Result<(), u32> {
        let io = |e: std::io::Error| match e.kind() {
            std::io::ErrorKind::NotFound => RESULT_PATH_NOT_FOUND,
            std::io::ErrorKind::AlreadyExists => RESULT_PATH_ALREADY_EXISTS,
            std::io::ErrorKind::PermissionDenied => RESULT_PERMISSION_DENIED,
            _ => RESULT_PATH_NOT_FOUND,
        };
        let rel = Self::read_path(k, c, 0);
        let p = rel.clone().map(|r| self.host(&r));
        match c.req.command_id {
            // CreateFile(u32 option, s64 size)
            0 => {
                let p = p?;
                if p.exists() {
                    return Err(RESULT_PATH_ALREADY_EXISTS);
                }
                if !p.parent().is_some_and(|d| d.is_dir()) {
                    return Err(RESULT_PATH_NOT_FOUND);
                }
                let f = fs::File::create(&p).map_err(io)?;
                f.set_len(c.req.u64_at(8)).map_err(io)?;
            }
            // DeleteFile
            1 => {
                let p = p?;
                if !p.is_file() {
                    return Err(RESULT_PATH_NOT_FOUND);
                }
                fs::remove_file(p).map_err(io)?;
            }
            // CreateDirectory
            2 => {
                let p = p?;
                if p.exists() {
                    return Err(RESULT_PATH_ALREADY_EXISTS);
                }
                fs::create_dir(p).map_err(io)?;
            }
            // DeleteDirectory (precisa estar vazio) / DeleteDirectoryRecursively
            3 | 4 => {
                let (p, rel) = (p?, rel?);
                if rel.as_os_str().is_empty() || !p.is_dir() {
                    return Err(RESULT_PATH_NOT_FOUND);
                }
                if c.req.command_id == 3 {
                    fs::remove_dir(p).map_err(|_| RESULT_PERMISSION_DENIED)?;
                } else {
                    fs::remove_dir_all(p).map_err(io)?;
                }
            }
            // RenameFile / RenameDirectory(origem, destino)
            5 | 6 => {
                let from = p?;
                let to = self.host(&Self::read_path(k, c, 1)?);
                let ok = if c.req.command_id == 5 {
                    from.is_file()
                } else {
                    from.is_dir()
                };
                if !ok {
                    return Err(RESULT_PATH_NOT_FOUND);
                }
                if to.exists() {
                    return Err(RESULT_PATH_ALREADY_EXISTS);
                }
                fs::rename(from, to).map_err(io)?;
            }
            // GetEntryType -> u32 (0 diretório, 1 arquivo)
            7 => {
                let p = p?;
                let t = if p.is_dir() {
                    0
                } else if p.is_file() {
                    1
                } else {
                    return Err(RESULT_PATH_NOT_FOUND);
                };
                c.resp.push_u32(t);
            }
            // OpenFile(u32 mode) -> IFile
            8 => {
                let p = p?;
                let mode = c.req.u32_at(0);
                if !p.is_file() {
                    return Err(RESULT_PATH_NOT_FOUND);
                }
                if mode & (OPEN_READ | OPEN_WRITE) == 0 {
                    return Err(RESULT_INVALID_OPEN_MODE);
                }
                let file = fs::OpenOptions::new()
                    .read(true)
                    .write(mode & OPEN_WRITE != 0)
                    .open(&p)
                    .map_err(io)?;
                c.new_objects.push(Box::new(File { file, mode }));
            }
            // OpenDirectory(u32 mode: 1 diretórios, 2 arquivos) -> IDirectory
            9 => {
                let p = p?;
                if !p.is_dir() {
                    return Err(RESULT_PATH_NOT_FOUND);
                }
                let mode = c.req.u32_at(0);
                let mut entries = Vec::new();
                let mut list: Vec<_> = fs::read_dir(&p)
                    .map_err(io)?
                    .filter_map(|e| e.ok())
                    .collect();
                list.sort_by_key(|e| e.file_name());
                for e in list {
                    let Ok(meta) = e.metadata() else { continue };
                    let is_dir = meta.is_dir();
                    if (is_dir && mode & 1 == 0) || (!is_dir && mode & 2 == 0) {
                        continue;
                    }
                    entries.push(dir_entry(
                        &e.file_name().to_string_lossy(),
                        is_dir,
                        if is_dir { 0 } else { meta.len() },
                    ));
                }
                c.new_objects.push(Box::new(Directory { entries, next: 0 }));
            }
            // Commit
            10 => {}
            // GetFreeSpaceSize / GetTotalSpaceSize -> s64 (valores fixos de um cartão de 32 GiB)
            11 => c.resp.push_u64(28 << 30),
            12 => c.resp.push_u64(32 << 30),
            // CleanDirectoryRecursively: apaga o conteúdo, mantém o diretório
            13 => {
                let p = p?;
                if !p.is_dir() {
                    return Err(RESULT_PATH_NOT_FOUND);
                }
                for e in fs::read_dir(&p).map_err(io)?.filter_map(|e| e.ok()) {
                    let path = e.path();
                    if path.is_dir() {
                        fs::remove_dir_all(path).map_err(io)?;
                    } else {
                        fs::remove_file(path).map_err(io)?;
                    }
                }
            }
            // GetFileTimeStampRaw -> { u64 created, modified, accessed; u8 is_valid; pad }
            14 => {
                let meta = fs::metadata(p?).map_err(io)?;
                let secs = |t: std::io::Result<std::time::SystemTime>| {
                    t.ok()
                        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                        .map(|d| d.as_secs())
                        .unwrap_or(0)
                };
                c.resp.push_u64(secs(meta.created()));
                c.resp.push_u64(secs(meta.modified()));
                c.resp.push_u64(secs(meta.accessed()));
                c.resp.push_u64(1);
            }
            _ => return Err(u32::MAX),
        }
        Ok(())
    }
}

/// `DirectoryEntry` (0x310 bytes): nome[0x301], pad[3], s8 tipo, pad[3], s64 tamanho.
fn dir_entry(name: &str, is_dir: bool, size: u64) -> [u8; DIR_ENTRY_SIZE] {
    let mut e = [0u8; DIR_ENTRY_SIZE];
    let n = name.as_bytes();
    let len = n.len().min(MAX_PATH - 1);
    e[..len].copy_from_slice(&n[..len]);
    e[0x304] = if is_dir { 0 } else { 1 };
    e[0x308..0x310].copy_from_slice(&size.to_le_bytes());
    e
}

impl Service for FileSystem {
    fn name(&self) -> &str {
        "IFileSystem"
    }

    fn call(&mut self, k: &mut Process, c: &mut Call) -> Outcome {
        match self.command(k, c) {
            Ok(()) => Outcome::Reply,
            Err(u32::MAX) => c.unimplemented("IFileSystem"),
            Err(code) => c.result(code),
        }
    }
}

struct File {
    file: fs::File,
    mode: u32,
}

impl File {
    fn command(&mut self, k: &mut Process, c: &mut Call) -> Result<(), u32> {
        let len = || self.file.metadata().map(|m| m.len()).unwrap_or(0);
        match c.req.command_id {
            // Read(u32 option, s64 offset, u64 size) -> u64 lidos, buffer B
            0 => {
                if self.mode & OPEN_READ == 0 {
                    return Err(RESULT_INVALID_OPEN_MODE);
                }
                let (offset, size) = (c.req.u64_at(8) as i64, c.req.u64_at(16));
                if offset < 0 {
                    return Err(RESULT_INVALID_OFFSET);
                }
                let buf = c.req.recv_buffers.first().copied().unwrap_or_default();
                let size = size.min(buf.size);
                let total = len();
                let n = size.min(total.saturating_sub(offset as u64)) as usize;
                let mut data = vec![0u8; n];
                self.file
                    .seek(SeekFrom::Start(offset as u64))
                    .map_err(|_| RESULT_OUT_OF_RANGE)?;
                self.file
                    .read_exact(&mut data)
                    .map_err(|_| RESULT_OUT_OF_RANGE)?;
                k.mem
                    .write_privileged(buf.address, &data)
                    .map_err(|_| RESULT_OUT_OF_RANGE)?;
                c.resp.push_u64(n as u64);
            }
            // Write(u32 option, s64 offset, u64 size), buffer A
            1 => {
                if self.mode & OPEN_WRITE == 0 {
                    return Err(RESULT_INVALID_OPEN_MODE);
                }
                let (offset, size) = (c.req.u64_at(8) as i64, c.req.u64_at(16));
                if offset < 0 {
                    return Err(RESULT_INVALID_OFFSET);
                }
                if offset as u64 + size > len() && self.mode & OPEN_APPEND == 0 {
                    return Err(RESULT_EXTENSION_WITHOUT_APPEND);
                }
                let buf = c.req.send_buffers.first().copied().unwrap_or_default();
                let mut data = vec![0u8; size.min(buf.size) as usize];
                k.mem
                    .read_privileged(buf.address, &mut data)
                    .map_err(|_| RESULT_OUT_OF_RANGE)?;
                self.file
                    .seek(SeekFrom::Start(offset as u64))
                    .map_err(|_| RESULT_OUT_OF_RANGE)?;
                self.file
                    .write_all(&data)
                    .map_err(|_| RESULT_PERMISSION_DENIED)?;
            }
            // Flush
            2 => self.file.flush().map_err(|_| RESULT_PERMISSION_DENIED)?,
            // SetSize(s64)
            3 => {
                if self.mode & OPEN_WRITE == 0 {
                    return Err(RESULT_INVALID_OPEN_MODE);
                }
                self.file
                    .set_len(c.req.u64_at(0))
                    .map_err(|_| RESULT_PERMISSION_DENIED)?;
            }
            // GetSize -> s64
            4 => c.resp.push_u64(len()),
            _ => return Err(u32::MAX),
        }
        Ok(())
    }
}

impl Service for File {
    fn name(&self) -> &str {
        "IFile"
    }

    fn call(&mut self, k: &mut Process, c: &mut Call) -> Outcome {
        match self.command(k, c) {
            Ok(()) => Outcome::Reply,
            Err(u32::MAX) => c.unimplemented("IFile"),
            Err(code) => c.result(code),
        }
    }
}

struct Directory {
    entries: Vec<[u8; DIR_ENTRY_SIZE]>,
    next: usize,
}

impl Service for Directory {
    fn name(&self) -> &str {
        "IDirectory"
    }

    fn call(&mut self, k: &mut Process, c: &mut Call) -> Outcome {
        match c.req.command_id {
            // Read -> s64 quantidade, buffer B com DirectoryEntry[]
            0 => {
                let buf = c.req.recv_buffers.first().copied().unwrap_or_default();
                let room = (buf.size as usize) / DIR_ENTRY_SIZE;
                let n = room.min(self.entries.len() - self.next);
                for i in 0..n {
                    let e = self.entries[self.next + i];
                    let _ = k
                        .mem
                        .write_privileged(buf.address + (i * DIR_ENTRY_SIZE) as u64, &e);
                }
                self.next += n;
                c.resp.push_u64(n as u64);
            }
            // GetEntryCount -> s64
            1 => c.resp.push_u64(self.entries.len() as u64),
            _ => return c.unimplemented("IDirectory"),
        }
        Outcome::Reply
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_normalization_stays_inside_root() {
        assert_eq!(normalize("/"), Some(vec![]));
        assert_eq!(
            normalize("/a/./b//c"),
            Some(vec!["a".into(), "b".into(), "c".into()])
        );
        assert_eq!(normalize("/a/b/../c"), Some(vec!["a".into(), "c".into()]));
        assert_eq!(normalize("/.."), None, "não pode sair da raiz");
        assert_eq!(normalize("/a/../../etc"), None);
        assert_eq!(normalize("relativo"), None);
        assert_eq!(normalize("/c:/windows"), None);
        assert_eq!(normalize("/a\\b"), None);
    }

    #[test]
    fn directory_entry_layout() {
        let e = dir_entry("save.bin", false, 1234);
        assert_eq!(&e[..8], b"save.bin");
        assert_eq!(e[8], 0);
        assert_eq!(e[0x304], 1);
        assert_eq!(
            u64::from_le_bytes(e[0x308..0x310].try_into().unwrap()),
            1234
        );
        assert_eq!(dir_entry("d", true, 0)[0x304], 0);
    }
}
