// SPDX-License-Identifier: GPL-3.0-only
//! Read only the vendor's raw six-word samples. The engine owns motion queries.
use crate::{Result, input::Report};
use std::{
    fs::{self, OpenOptions},
    io::{self, Read, Write},
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use windows::Win32::{Foundation::HANDLE, System::IO::CancelSynchronousIo};

#[derive(Default)]
struct Sample {
    axes: [u8; 12],
    stamp: Option<Instant>,
    logged: bool,
}
impl Sample {
    fn accept(&mut self, p: &[u8], now: Instant) {
        if p.len() != 64 || p[0] != 2 || p[1] != 0x35 || p[22] != 0xe7 {
            return;
        }
        self.axes.copy_from_slice(&p[2..14]);
        self.stamp = (self.axes != [0; 12]).then_some(now);
        if self.stamp.is_some() {
            self.logged = false
        }
    }
    fn apply(&self, frame: &mut Report, now: Instant) -> bool {
        let live = self
            .stamp
            .and_then(|at| now.checked_duration_since(at))
            .is_some_and(|age| age < Duration::from_millis(120));
        if live {
            frame[19..31].copy_from_slice(&self.axes)
        } else {
            frame[19..31].fill(0)
        }
        live
    }
}
pub struct Motion {
    path: PathBuf,
    stop: Arc<AtomicBool>,
    sample: Arc<Mutex<Sample>>,
    retry: Instant,
    reader: Option<JoinHandle<()>>,
}
impl Motion {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            stop: Arc::default(),
            sample: Arc::default(),
            retry: Instant::now(),
            reader: None,
        }
    }
    pub fn apply(&mut self, frame: &mut Report) -> bool {
        let now = Instant::now();
        if now >= self.retry && self.reader.as_ref().is_none_or(JoinHandle::is_finished) {
            self.sample.lock().unwrap().stamp = None;
            self.retry = now + Duration::from_millis(250);
            let (path, sample, stop) = (self.path.clone(), self.sample.clone(), self.stop.clone());
            self.reader = Some(thread::spawn(move || {
                let read = || -> io::Result<()> {
                    let mut file = OpenOptions::new().read(true).share_mode(3).open(path)?;
                    let mut report = [0; 64];
                    while !stop.load(Ordering::Acquire) {
                        let n = file.read(&mut report)?;
                        if n == 0 {
                            break;
                        }
                        sample.lock().unwrap().accept(&report[..n], Instant::now());
                    }
                    Ok(())
                };
                if read().is_err() && !stop.load(Ordering::Acquire) {
                    let mut s = sample.lock().unwrap();
                    if !s.logged {
                        s.logged = true;
                        drop(s);
                        let _ = writeln!(io::stdout(), "MOTION_UNAVAILABLE");
                    }
                }
            }));
        }
        self.sample.lock().unwrap().apply(frame, Instant::now())
    }
    pub fn close(&mut self) -> Result<()> {
        self.stop.store(true, Ordering::Release);
        if let Some(reader) = self.reader.take() {
            let start = Instant::now();
            // Cancellation may race the first read. Repeat until that read returns.
            while !reader.is_finished() {
                let _ = unsafe { CancelSynchronousIo(HANDLE(reader.as_raw_handle())) };
                if start.elapsed() >= Duration::from_millis(500) {
                    return Err("Motion reader did not stop.".into());
                }
                thread::sleep(Duration::from_millis(2));
            }
            reader.join().map_err(|_| "Motion reader failed.")?;
        }
        Ok(())
    }
}
impl Drop for Motion {
    fn drop(&mut self) {
        let _ = self.close();
    }
}

pub fn self_test() -> Result<()> {
    let mut sample = Sample::default();
    let mut input = [0; 33];
    let mut report = [0; 64];
    let now = Instant::now();
    report[..2].copy_from_slice(&[2, 0x35]);
    for (i, v) in report[2..14].iter_mut().enumerate() {
        *v = 129 + i as u8
    }
    sample.accept(&report, now);
    assert!(!sample.apply(&mut input, now));
    report[22] = 0xe7;
    sample.accept(&report, now);
    assert!(sample.apply(&mut input, now));
    assert_eq!(input[19..31], report[2..14]);
    assert!(!sample.apply(&mut input, now + Duration::from_millis(120)));
    assert_eq!(input, [0; 33]);

    let path =
        std::env::temp_dir().join(format!("bth-motion-{}.bin", uuid::Uuid::new_v4().simple()));
    let mut stream = Motion::new(&path);
    stream.apply(&mut input);
    let start = Instant::now();
    while !stream.reader.as_ref().unwrap().is_finished() {
        if start.elapsed() >= Duration::from_secs(1) {
            return Err("Motion reader did not finish its failed open.".into());
        }
        thread::sleep(Duration::from_millis(10));
    }
    fs::write(&path, report)?;
    while !stream.apply(&mut input) && start.elapsed() < Duration::from_secs(2) {
        thread::sleep(Duration::from_millis(20))
    }
    let result = stream.close();
    fs::remove_file(path)?;
    result?;
    assert_eq!(input[19..31], report[2..14]);
    Ok(())
}
#[test]
fn motion_expiry_and_retry() {
    self_test().unwrap()
}
