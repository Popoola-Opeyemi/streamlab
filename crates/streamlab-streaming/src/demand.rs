#[cfg(unix)]
mod platform {
    use std::{
        fs::{self, File, OpenOptions},
        io::{self, Read},
        os::unix::fs::OpenOptionsExt,
        path::{Path, PathBuf},
    };

    use anyhow::{Context, Result};
    use nix::{sys::stat::Mode, unistd::mkfifo};

    pub(crate) struct Demand {
        pipe: File,
        path: PathBuf,
    }

    impl Demand {
        pub(crate) fn open(dir: &Path, generation: u64) -> Result<Self> {
            let path = dir.join(format!("demand-{generation}"));
            mkfifo(&path, Mode::S_IRUSR | Mode::S_IWUSR)
                .context("could not create the MediaMTX demand pipe")?;
            match OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(&path)
            {
                Ok(pipe) => Ok(Self { pipe, path }),
                Err(error) => {
                    let _ = fs::remove_file(path);
                    Err(error).context("could not open the MediaMTX demand pipe")
                }
            }
        }

        pub(crate) fn hook(&self) -> String {
            // Only a generated ASCII basename enters the command. The writer stays
            // open for the lifetime of the hook, including MediaMTX's idle grace.
            format!(
                "/bin/sh demand.sh {}",
                self.path.file_name().unwrap().to_string_lossy()
            )
        }

        pub(crate) fn requested(&mut self) -> Result<bool> {
            let mut event = [0; 64];
            match self.pipe.read(&mut event) {
                Ok(count) => Ok(count != 0),
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => Ok(true),
                Err(error) => Err(error).context("could not read MediaMTX demand state"),
            }
        }
    }

    impl Drop for Demand {
        fn drop(&mut self) {
            let _ = fs::remove_file(&self.path);
        }
    }
}

#[cfg(not(unix))]
mod platform {
    use std::path::Path;

    use anyhow::{bail, Result};

    pub(crate) struct Demand;

    impl Demand {
        pub(crate) fn open(_: &Path, _: u64) -> Result<Self> {
            bail!("on-demand publication requires a Unix host")
        }

        pub(crate) fn hook(&self) -> String {
            unreachable!()
        }

        pub(crate) fn requested(&mut self) -> Result<bool> {
            unreachable!()
        }
    }
}

pub(crate) use platform::Demand;
