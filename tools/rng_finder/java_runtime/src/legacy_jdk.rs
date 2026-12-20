//! Locate the pinned Java 8 files. Callers still verify the original digests.
use std::{
    env, io,
    path::{Path, PathBuf},
};

const ORIGINAL: &str = "/usr/lib/jvm/java-8-openjdk";

pub fn legacy_jdk_file(path: &Path) -> io::Result<PathBuf> {
    let home = env::var_os("RNG_PINNED_JDK8_HOME");
    locate(path, home.as_deref().map(Path::new))
}

pub fn jdk8u514_file(path: &Path) -> io::Result<PathBuf> {
    let home = env::var_os("RNG_PINNED_JDK8U514_HOME");
    locate(path, home.as_deref().map(Path::new))
}

fn locate(path: &Path, home: Option<&Path>) -> io::Result<PathBuf> {
    let (Some(home), Ok(relative)) = (home, path.strip_prefix(ORIGINAL)) else {
        return Ok(path.to_owned());
    };
    let invalid = || io::Error::new(io::ErrorKind::InvalidInput, "Invalid pinned JDK8 location");
    if !matches!(
        relative.to_str(),
        Some(
            "bin/java"
                | "jre/bin/java"
                | "bin/javac"
                | "jre/lib/rt.jar"
                | "lib/tools.jar"
                | "jre/lib/amd64/server/libjvm.so"
        )
    ) || !home.is_absolute()
        || home.canonicalize()? != home
    {
        return Err(invalid());
    }
    // Arch's bin/java is a relative link to jre/bin/java.
    let file = home.join(relative).canonicalize()?;
    if !file.starts_with(home) || !file.is_file() {
        return Err(invalid());
    }
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::symlink};

    #[test]
    fn opt_in_is_limited_to_the_declared_layout() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().canonicalize().unwrap();
        let original = Path::new(ORIGINAL).join("bin/java");
        assert_eq!(locate(&original, None).unwrap(), original);
        assert!(locate(&original, Some(Path::new("."))).is_err());
        let other = Path::new("/other/bin/java");
        assert_eq!(locate(other, Some(&home)).unwrap(), other);
        assert!(locate(&Path::new(ORIGINAL).join("bin/other"), Some(&home)).is_err());
        assert!(locate(&original, Some(&home)).is_err());
        fs::create_dir_all(home.join("jre/bin")).unwrap();
        fs::create_dir(home.join("bin")).unwrap();
        let java = home.join("jre/bin/java");
        fs::write(&java, b"fixture").unwrap();
        symlink("../jre/bin/java", home.join("bin/java")).unwrap();
        assert_eq!(locate(&original, Some(&home)).unwrap(), java);
        let outside = tempfile::NamedTempFile::new().unwrap();
        symlink(outside.path(), home.join("bin/javac")).unwrap();
        assert!(locate(&Path::new(ORIGINAL).join("bin/javac"), Some(&home)).is_err());
    }
}
