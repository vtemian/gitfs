//! Single-reader companion for the isolated plain-checkout benchmark.
//! Only the lab can signal a completed pull over stdin. The chroot sees
//! a query-only socket. No authentication or service deployment is assumed.
#![allow(dead_code)]
#[path = "src/cache.rs"]
mod cache;
#[path = "src/config.rs"]
mod config;
#[path = "src/diagnostic.rs"]
mod diagnostic;
#[path = "src/lfs.rs"]
mod lfs;
#[path = "src"]
mod sources {
    pub mod search;
}
pub use sources::search;

mod fs {
    pub fn errno(code: i32) -> std::io::Error {
        std::io::Error::from_raw_os_error(code)
    }
}

use git2::Repository;
use search::Index;
use std::{
    collections::HashSet,
    io::{self, BufRead, Read, Write},
    os::unix::{
        fs::PermissionsExt,
        net::{UnixListener, UnixStream},
    },
    path::Path,
    sync::{Arc, Mutex},
};

const DIRECTORY: &str = "memory/archive";

fn serve(mut stream: UnixStream, index: &Mutex<Option<Index>>) -> anyhow::Result<()> {
    let dir = Path::new("repo").join(DIRECTORY);
    // One-byte request length. Responses carry a u32 JSON byte count.
    let mut request = [0u8; 255];
    let mut len = [0u8];
    while stream.read(&mut len)? != 0 {
        anyhow::ensure!((1..=237).contains(&len[0]));
        let query = &mut request[..len[0] as usize];
        stream.read_exact(query)?;
        let reply = {
            let mut slot = index.lock().unwrap();
            if let Some(mut active) = slot.take_if(|index| index.pending())
                && active.refresh(&dir, true)?
            {
                *slot = Some(active);
            }
            if slot.is_none() {
                *slot = Some(Index::build(&dir, true, None)?);
            }
            // Copy the borrowed answer before unlocking, just like FUSE's
            // callback. Never hold the index lock while writing to a client.
            slot.as_mut()
                .unwrap()
                .query(std::str::from_utf8(query)?)?
                .to_vec()
        };
        stream.write_all(&(reply.len() as u32).to_le_bytes())?;
        stream.write_all(&reply)?;
    }
    Ok(())
}

fn main() -> anyhow::Result<()> {
    let repo = Repository::open("repo")?;
    let mut tree = repo.head()?.peel_to_tree()?;
    let socket = "sandbox/index.sock";
    let listener = UnixListener::bind(socket)?;
    std::fs::set_permissions(socket, std::fs::Permissions::from_mode(0o666))?;
    let index = Arc::new(Mutex::new(None));
    let state = index.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            serve(stream.unwrap(), &state).unwrap();
        }
    });
    println!("ready");
    for line in io::stdin().lock().lines() {
        anyhow::ensure!(line? == "pulled");
        let next = repo.head()?.peel_to_tree()?;
        // Same change set as repository::integrate, including both names
        // and ancestors. The harness serializes pulls and queries.
        let mut paths = HashSet::new();
        for delta in repo
            .diff_tree_to_tree(Some(&tree), Some(&next), None)?
            .deltas()
        {
            for path in [delta.old_file().path(), delta.new_file().path()]
                .into_iter()
                .flatten()
            {
                paths.extend(path.ancestors().map(Path::to_owned));
            }
        }
        let mut slot = index.lock().unwrap();
        if let Some(active) = slot.as_mut()
            && !active.invalidate(Path::new(DIRECTORY), &paths)
        {
            *slot = None;
        }
        tree = next;
        println!("updated");
    }
    Ok(())
}
