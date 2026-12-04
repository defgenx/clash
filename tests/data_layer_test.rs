mod helpers;

use clash::domain::ports::DataRepository;
use clash::infrastructure::fs::backend::FsBackend;

use helpers::test_data_dir::TestDataDir;

/// The fixtures hold workflow items only: a data dir with no `projects/` and
/// no scratch folder lists nothing rather than failing.
#[test]
fn test_fixtures_list_no_sessions_or_scratches() {
    let test_dir = TestDataDir::new();
    let backend = FsBackend::new(test_dir.path.clone());

    assert!(backend.load_sessions().unwrap().is_empty());
    assert!(backend.load_scratch_notes().unwrap().is_empty());
}
