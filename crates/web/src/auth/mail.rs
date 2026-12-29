use std::{
    io::{self, Write},
    path::PathBuf,
};
use uuid::Uuid;

pub trait Outbox: Send + Sync {
    fn deliver(
        &self,
        request: Uuid,
        address: &str,
        code: &str,
        ttl: std::time::Duration,
    ) -> io::Result<()>;
}

/// Fixture only. Reading a local file never proves ownership of a mailbox.
pub struct DemoOutbox(pub PathBuf);

impl Outbox for DemoOutbox {
    fn deliver(
        &self,
        request: Uuid,
        address: &str,
        code: &str,
        ttl: std::time::Duration,
    ) -> io::Result<()> {
        use std::fs::{DirBuilder, OpenOptions};
        let mut dir = DirBuilder::new();
        let mut file = OpenOptions::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
            dir.mode(0o700);
            file.mode(0o600);
        }
        dir.recursive(true).create(&self.0)?;
        let mut output = file
            .create_new(true)
            .write(true)
            .open(self.0.join(format!("{request}.txt")))?;
        writeln!(
            output,
            "Finpoise demo for {address}\nConfirmation code (expires in {} seconds)\n{code}",
            ttl.as_secs()
        )
    }
}
