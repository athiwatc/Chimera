use anyhow::{Context, Result};
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

use crate::Harness;

pub struct Operation {
    path: PathBuf,
    record: Value,
}

impl Operation {
    pub fn new(project: &Path, harness: Harness, prompt: &str, key: Option<&str>) -> Result<Self> {
        let dir = std::env::var_os("CHIMERA_STATE_DIR")
            .map(PathBuf::from)
            .or_else(|| std::env::home_dir().map(|h| h.join(".chimera")))
            .context("Set CHIMERA_STATE_DIR to a private state directory.")?
            .join("operations");

        let id = crate::model::digest(&serde_json::to_vec(&(
            project,
            harness,
            key.is_some(),
            key.unwrap_or(prompt),
        ))?);
        let path = dir.join(&id);
        Ok(Self {
            path,
            record: json!({"operationId":id,"harness":harness,"status":"preparing","sessionId":null}),
        })
    }

    pub fn previous(&self) -> Result<Option<Value>> {
        match fs::read(&self.path) {
            Ok(bytes) => Ok(Some(serde_json::from_slice(&bytes)?)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    pub fn reserve(&self) -> Result<Option<Value>> {
        let mut directories = fs::DirBuilder::new();
        directories.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            directories.mode(0o700);
        }
        directories.create(self.path.parent().unwrap())?;
        match self.file()?.persist_noclobber(&self.path) {
            Ok(_) => Ok(None),
            Err(e) if e.error.kind() == std::io::ErrorKind::AlreadyExists => Ok(Some(
                self.previous()?
                    .context("The existing operation receipt disappeared.")?,
            )),
            Err(e) => Err(e.into()),
        }
    }

    pub fn interrupted(&mut self, reason: &str) -> Result<Value> {
        let status = if self.record["status"] == "preparing" {
            "notStarted"
        } else {
            "completionUnknown"
        };
        self.record["reason"] = json!(match reason {
            "timedOut" | "canceled" => reason,
            _ => "harnessError",
        });
        self.update(status, None)?;
        let mut result = self.result();
        result["reason"] = json!(reason);
        Ok(result)
    }

    fn file(&self) -> Result<tempfile::NamedTempFile> {
        let mut file = tempfile::NamedTempFile::new_in(self.path.parent().unwrap())?;
        file.write_all(&serde_json::to_vec(&self.record)?)?;
        file.as_file().sync_all()?;
        Ok(file)
    }
    pub fn update(&mut self, status: &str, session: Option<&str>) -> Result<()> {
        self.record["status"] = json!(status);
        if let Some(id) = session {
            self.record["sessionId"] = json!(id);
        }
        self.file()?.persist(&self.path)?;
        Ok(())
    }
    pub fn result(&self) -> Value {
        self.record.clone()
    }
}
