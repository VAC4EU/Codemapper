//! The directory of a version of a non-UMLS vocabulary. Its script writes all
//! tables of the alignment to `generated/`.

use std::path::{Path, PathBuf};

use anyhow::Context as _;

pub const CODES: &str = "codes.csv";
pub const HIERARCHY: &str = "hierarchy.csv";
pub const TARGETS: &str = "targets.csv";
pub const MANUAL: &str = "manual.csv";
const TABLES: [&str; 3] = [CODES, HIERARCHY, TARGETS];
const SCRIPT: &str = "generate.py";
const GENERATED: &str = "generated";

pub struct VocabularyDir {
    dir: PathBuf,
}

impl VocabularyDir {
    /// Checks everything that can be checked before the script runs
    pub fn open(dir: &Path) -> anyhow::Result<Self> {
        anyhow::ensure!(dir.is_dir(), "no directory {}", dir.display());
        let script = dir.join(SCRIPT);
        anyhow::ensure!(script.is_file(), "no file {}", script.display());
        Ok(Self {
            dir: dir.to_owned(),
        })
    }

    pub async fn generate(&self, database_url: &str) -> anyhow::Result<()> {
        let generated = self.dir.join(GENERATED);
        std::fs::create_dir_all(&generated)
            .with_context(|| format!("cannot create {}", generated.display()))?;
        for table in TABLES {
            let path = generated.join(table);
            if path.exists() {
                std::fs::remove_file(&path)
                    .with_context(|| format!("cannot remove {}", path.display()))?;
            }
        }
        // A relative program would be resolved in the directory it runs in
        let program = std::path::absolute(self.dir.join(SCRIPT))?;
        tracing::info!(program = %program.display(), "align");
        let status = tokio::process::Command::new(&program)
            .current_dir(&self.dir)
            .env("COMAP_BIN", std::env::current_exe()?)
            .env("COMAP_DATABASE_URL", database_url)
            .status()
            .await
            .with_context(|| format!("cannot run {}", program.display()))?;
        anyhow::ensure!(status.success(), "{} failed: {status}", program.display());
        Ok(())
    }

    pub fn table(&self, table: &str) -> anyhow::Result<PathBuf> {
        let path = self.dir.join(GENERATED).join(table);
        anyhow::ensure!(
            path.exists(),
            "{} did not write {}",
            self.dir.join(SCRIPT).display(),
            path.display()
        );
        Ok(path)
    }

    pub fn manual(&self) -> Option<PathBuf> {
        let path = self.dir.join(MANUAL);
        if path.exists() { Some(path) } else { None }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::PermissionsExt as _;

    use super::*;

    struct TestDir(PathBuf);

    impl TestDir {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("comap-{}-{name}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn script(self, body: &str) -> Self {
            let path = self.0.join(SCRIPT);
            std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
            self
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[tokio::test]
    async fn reads_generated_files() {
        let test =
            TestDir::new("generated").script("cd generated && touch codes.csv hierarchy.csv");
        std::fs::create_dir(test.0.join(GENERATED)).unwrap();
        std::fs::write(test.0.join(GENERATED).join(TARGETS), "old").unwrap();
        let dir = VocabularyDir::open(&test.0).unwrap();
        dir.generate("").await.unwrap();
        assert_eq!(
            dir.table(CODES).unwrap(),
            test.0.join(GENERATED).join(CODES)
        );
        assert!(dir.table(TARGETS).is_err());
    }

    #[tokio::test]
    async fn fails_if_the_script_fails() {
        let test = TestDir::new("fails").script("exit 1");
        let dir = VocabularyDir::open(&test.0).unwrap();
        assert!(dir.generate("").await.is_err());
    }

    #[test]
    fn needs_the_script() {
        let test = TestDir::new("no-script");
        assert!(VocabularyDir::open(&test.0).is_err());
        assert!(VocabularyDir::open(Path::new("/no/such/dir")).is_err());
    }
}
