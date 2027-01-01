use std::{
    collections::VecDeque,
    fmt, io,
    process::{ExitStatus, Stdio},
    sync::{Arc, Mutex},
    time::Duration,
};

use tokio::{
    io::{AsyncRead, AsyncReadExt},
    process::{Child, Command},
    task::JoinHandle,
    time,
};

const LOG_BYTES: usize = 8 * 1024;

#[derive(Debug)]
pub(crate) struct ReapError {
    name: &'static str,
    source: io::Error,
}

impl ReapError {
    pub(crate) fn new(name: &'static str, source: io::Error) -> Self {
        Self { name, source }
    }
}

impl fmt::Display for ReapError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "could not reap {}: {}", self.name, self.source)
    }
}

impl std::error::Error for ReapError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.source)
    }
}

pub(crate) struct Process {
    child: Child,
    log: Arc<Mutex<VecDeque<u8>>>,
    drains: [JoinHandle<()>; 2],
}

impl Process {
    pub(crate) fn spawn(command: &mut Command) -> io::Result<Self> {
        let mut child = command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()?;
        let log = Arc::new(Mutex::new(VecDeque::with_capacity(LOG_BYTES)));
        let drains = [
            tokio::spawn(drain(child.stdout.take().unwrap(), log.clone())),
            tokio::spawn(drain(child.stderr.take().unwrap(), log.clone())),
        ];
        Ok(Self { child, log, drains })
    }

    pub(crate) fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        self.child.try_wait()
    }

    pub(crate) async fn wait(&mut self) -> io::Result<ExitStatus> {
        self.child.wait().await
    }

    pub(crate) async fn stop(&mut self) -> io::Result<()> {
        if self.try_wait()?.is_none() {
            #[cfg(unix)]
            if let Some(pid) = self.child.id() {
                use nix::{
                    sys::signal::{kill, Signal},
                    unistd::Pid,
                };
                let _ = kill(Pid::from_raw(pid as i32), Signal::SIGTERM);
                if let Ok(exit) = time::timeout(Duration::from_secs(2), self.wait()).await {
                    exit?;
                    return Ok(());
                }
            }
            self.child.start_kill()?;
            time::timeout(Duration::from_secs(3), self.wait()).await??;
        }
        Ok(())
    }

    pub(crate) async fn terminate(&mut self) -> io::Result<()> {
        #[cfg(unix)]
        if let Some(id) = self.child.id() {
            use nix::{
                sys::signal::{kill, Signal},
                unistd::Pid,
            };

            let _ = kill(Pid::from_raw(id as i32), Signal::SIGINT);
            if let Ok(exit) = time::timeout(Duration::from_secs(3), self.wait()).await {
                exit?;
                return Ok(());
            }
        }
        self.stop().await
    }

    pub(crate) fn diagnostic(&self) -> String {
        let mut log = self.log.lock().unwrap();
        String::from_utf8_lossy(log.make_contiguous())
            .trim()
            .to_owned()
    }

    pub(crate) async fn collect_logs(&mut self) {
        for task in &mut self.drains {
            if !task.is_finished()
                && time::timeout(Duration::from_millis(100), &mut *task)
                    .await
                    .is_err()
            {
                task.abort();
            }
        }
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        for task in &self.drains {
            task.abort();
        }
    }
}

async fn drain(mut pipe: impl AsyncRead + Unpin, log: Arc<Mutex<VecDeque<u8>>>) {
    let mut chunk = [0; 4096];
    while let Ok(count) = pipe.read(&mut chunk).await {
        if count == 0 {
            return;
        }
        let mut log = log.lock().unwrap();
        let excess = (log.len() + count).saturating_sub(LOG_BYTES);
        log.drain(..excess);
        log.extend(&chunk[..count]);
    }
}

#[cfg(test)]
mod log_tests {
    use super::*;

    #[tokio::test]
    async fn retains_only_the_tail_even_without_newlines() {
        let mut input = vec![b'x'; LOG_BYTES * 3];
        input.extend_from_slice(b"last error");
        let log = Arc::new(Mutex::new(VecDeque::new()));
        drain(input.as_slice(), log.clone()).await;
        let mut log = log.lock().unwrap();
        assert_eq!(log.len(), LOG_BYTES);
        assert!(log.make_contiguous().ends_with(b"last error"));
    }
}
