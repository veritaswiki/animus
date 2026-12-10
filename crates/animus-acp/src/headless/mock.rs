use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex as StdMutex; // ASYNC-SYNC-OK: test-support mock only, lock dropped before await
use std::time::Duration;

use async_trait::async_trait;

use super::executor::{CommandExecutor, CommandOutput};
use crate::config::assert_no_agent_flag;
use crate::error::AcpError;

#[derive(Debug, Clone)]
pub struct RecordedInvocation {
    pub binary: String,
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
    pub working_dir: Option<PathBuf>,
}

pub struct MockCommandExecutor {
    next_output: StdMutex<CommandOutput>,
    invocations: StdMutex<Vec<RecordedInvocation>>,
}

impl MockCommandExecutor {
    pub fn with_stdout(stdout: impl Into<String>) -> Self {
        Self {
            next_output: StdMutex::new(CommandOutput {
                exit_code: Some(0),
                stdout: stdout.into(),
                stderr: String::new(),
            }),
            invocations: StdMutex::new(Vec::new()),
        }
    }

    pub fn with_failure(exit_code: i32, stderr: impl Into<String>) -> Self {
        Self {
            next_output: StdMutex::new(CommandOutput {
                exit_code: Some(exit_code),
                stdout: String::new(),
                stderr: stderr.into(),
            }),
            invocations: StdMutex::new(Vec::new()),
        }
    }

    pub fn invocations(&self) -> Vec<RecordedInvocation> {
        self.invocations
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
}

#[async_trait]
impl CommandExecutor for MockCommandExecutor {
    async fn execute(
        &self,
        binary: &str,
        args: &[String],
        env: &BTreeMap<String, String>,
        working_dir: Option<&PathBuf>,
        _timeout: Duration,
    ) -> Result<CommandOutput, AcpError> {
        assert_no_agent_flag(args)?;
        self.invocations
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(RecordedInvocation {
                binary: binary.to_string(),
                args: args.to_vec(),
                env: env.clone(),
                working_dir: working_dir.cloned(),
            });
        Ok(self
            .next_output
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone())
    }
}
