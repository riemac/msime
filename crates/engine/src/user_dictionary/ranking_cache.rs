//! 本机 Fcitx 的选词路径。只复用主词库的 SQLite 连接，不缓存查询结果。
//! 读写连接彼此独立。关闭词库、切换路径、文件被替换或权限变化时释放旧连接。
use super::journal::open_database;
use crate::error::Result;
use rusqlite::{Connection, OpenFlags};
use std::ops::{Deref, DerefMut};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::thread::{self, ThreadId};

#[derive(PartialEq, Eq)]
struct Identity {
    path: PathBuf,
    owner: ThreadId,
    dev: u64,
    ino: u64,
    mode: u32,
    uid: u32,
    gid: u32,
}

fn identity(path: &Path) -> Option<Identity> {
    if path.file_name()? != crate::assets::MAIN_DICTIONARY {
        return None;
    }
    let path = crate::paths::sqlite_path_no_follow(path).ok()?;
    let meta = std::fs::symlink_metadata(&path).ok()?;
    if !meta.is_file() || meta.nlink() != 1 {
        return None;
    }
    Some(Identity {
        path,
        owner: thread::current().id(),
        dev: meta.dev(),
        ino: meta.ino(),
        mode: meta.mode(),
        uid: meta.uid(),
        gid: meta.gid(),
    })
}

struct Pool {
    generation: u64,
    idle: [Option<(Identity, Connection)>; 2],
}
static POOL: Mutex<Pool> = Mutex::new(Pool {
    generation: 0,
    idle: [None, None],
});

fn pool() -> MutexGuard<'static, Pool> {
    POOL.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(super) fn close() {
    let mut pool = pool();
    pool.generation = pool.generation.wrapping_add(1);
    pool.idle = [None, None];
}

pub(super) struct Lease {
    connection: Option<Connection>,
    identity: Option<Identity>,
    generation: u64,
    slot: usize,
}
impl Deref for Lease {
    type Target = Connection;
    fn deref(&self) -> &Connection {
        self.connection.as_ref().expect("借用中")
    }
}
impl DerefMut for Lease {
    fn deref_mut(&mut self) -> &mut Connection {
        self.connection.as_mut().expect("借用中")
    }
}
impl Drop for Lease {
    fn drop(&mut self) {
        let Some(id) = self.identity.take() else {
            return;
        };
        let Some(connection) = self.connection.take() else {
            return;
        };
        // 出错或未提交的事务按原来的短连接语义关闭，避免把未结束的事务带进下一次选词。
        if !connection.is_autocommit() || thread::panicking() {
            return;
        }
        let mut pool = pool();
        if pool.generation == self.generation && pool.idle[self.slot].is_none() {
            pool.idle[self.slot] = Some((id, connection));
        }
    }
}

fn acquire(path: &Path, write: bool) -> Result<Lease> {
    let slot = usize::from(write);
    let mut id = identity(path);
    let (generation, old) = {
        let mut pool = pool();
        (pool.generation, pool.idle[slot].take())
    };
    let connection = match old {
        Some((ref prior, conn)) if Some(prior) == id.as_ref() => conn,
        _ => {
            let flags = if write {
                OpenFlags::SQLITE_OPEN_READ_WRITE
            } else {
                OpenFlags::SQLITE_OPEN_READ_ONLY
            };
            let conn = open_database(path, flags)?;
            if identity(path) != id {
                id = None;
            }
            conn
        }
    };
    Ok(Lease {
        connection: Some(connection),
        identity: id,
        generation,
        slot,
    })
}

pub(super) fn reader(path: &Path) -> Result<Option<Lease>> {
    if !path.try_exists()? {
        return Ok(None);
    }
    acquire(path, false).map(Some)
}

pub(super) fn writer(path: &Path) -> Result<Lease> {
    acquire(path, true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db(path: &Path, n: i32) {
        let c = Connection::open(path).unwrap();
        c.execute_batch("CREATE TABLE v(n INTEGER)").unwrap();
        c.execute("INSERT INTO v VALUES(?1)", [n]).unwrap();
    }

    fn get(path: &Path) -> i32 {
        reader(path)
            .unwrap()
            .unwrap()
            .query_row("SELECT n FROM v", [], |r| r.get(0))
            .unwrap()
    }

    #[test]
    fn ranking_cache_tracks_new_rows_and_replacements() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(crate::assets::MAIN_DICTIONARY);
        db(&path, 2);
        assert_eq!(get(&path), 2);
        let w = writer(&path).unwrap();
        w.execute("UPDATE v SET n=7", []).unwrap();
        drop(w);
        assert_eq!(get(&path), 7);
        let temp = dir.path().join("next");
        db(&temp, 20);
        std::fs::rename(temp, &path).unwrap();
        assert_eq!(get(&path), 20);
        writer(&path)
            .unwrap()
            .execute("UPDATE v SET n=11", [])
            .unwrap();
        assert_eq!(get(&path), 11);
        std::fs::remove_file(&path).unwrap();
        assert!(writer(&path).is_err());
        assert!(reader(&path).unwrap().is_none());
        close();
    }

    #[test]
    fn ranking_cache_rolls_back_and_rechecks_paths() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(crate::assets::MAIN_DICTIONARY);
        db(&path, 3);
        let w = writer(&path).unwrap();
        w.execute_batch("BEGIN IMMEDIATE; UPDATE v SET n=8;")
            .unwrap();
        drop(w);
        assert_eq!(get(&path), 3);
        let old = dir.path().join("old");
        std::fs::rename(&path, &old).unwrap();
        std::os::unix::fs::symlink(&old, &path).unwrap();
        assert!(reader(&path).is_err());
        assert!(writer(&path).is_err());
        close();
    }

    #[test]
    fn ranking_cache_drops_leases_after_quiesce() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(crate::assets::MAIN_DICTIONARY);
        db(&path, 3);
        let w = writer(&path).unwrap();
        w.execute_batch("CREATE TEMP TABLE probe(v INTEGER)")
            .unwrap();
        std::thread::spawn(close).join().unwrap();
        drop(w);
        let count: i32 = writer(&path)
            .unwrap()
            .query_row(
                "SELECT COUNT(*) FROM sqlite_temp_master WHERE name='probe'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(count, 0);
        close();
    }
}
