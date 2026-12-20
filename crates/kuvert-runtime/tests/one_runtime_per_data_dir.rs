//! One runtime per data directory: a second kuvert on the same data would send the same Slack
//! reply twice (the claim on an entry lives in one process), so it does not start.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use kuvert_runtime::config::Config;
use kuvert_runtime::runtime::{Runtime, StartError};
use kuvert_runtime::secrets::MemorySecrets;

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("kuvert-lock-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

fn start(dir: &Path) -> Result<Runtime, StartError> {
    let config = Config {
        sample: false,
        data_dir: dir.to_path_buf(),
        ..Config::from_env()
    };
    Runtime::start(config, Arc::new(MemorySecrets::with(&[])), None)
}

#[test]
fn a_second_runtime_on_the_same_data_directory_does_not_start() {
    let (a, b) = (temp_dir("a"), temp_dir("b"));

    let first = start(&a).unwrap();
    match start(&a) {
        Err(e @ StartError::AlreadyRunning) => {
            assert_eq!(e.to_string(), "kuvert はもう起動しています");
        }
        Err(e) => panic!("{e}"),
        Ok(_) => panic!("a second runtime started on the same data directory"),
    }

    // Another data directory belongs to another kuvert.
    let other = start(&b).unwrap();

    // Once the first one has stopped, the directory can be opened again.
    first.shutdown();
    let again = start(&a).unwrap();

    again.shutdown();
    other.shutdown();
    let _ = std::fs::remove_dir_all(&a);
    let _ = std::fs::remove_dir_all(&b);
}
