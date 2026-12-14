//! The job queue: films waiting to be made, one at a time (so only one
//! model is ever in memory). The queue is saved, so it survives restarts.

use crate::job::{JobError, JobEvent, JobOutcome, run_job};
use crate::ports::{PortError, Ports, ProjectStore};
use crate::stop::StopSignal;

pub struct JobQueue;

/// What happened to the job at the front of the queue.
#[derive(Debug)]
pub struct QueueRun {
    pub project_id: String,
    pub result: Result<JobOutcome, JobError>,
}

impl JobQueue {
    /// Adds a project at the back. Adding it twice does nothing.
    pub fn enqueue(store: &mut dyn ProjectStore, project_id: &str) -> Result<(), PortError> {
        let mut ids = store.load_queue()?;
        if !ids.iter().any(|id| id == project_id) {
            ids.push(project_id.to_string());
            store.save_queue(&ids)?;
        }
        Ok(())
    }

    pub fn pending(store: &dyn ProjectStore) -> Result<Vec<String>, PortError> {
        store.load_queue()
    }

    /// Runs the job at the front. A finished or failed job leaves the
    /// queue; a stopped job stays at the front and carries on next time.
    /// A failed project keeps its progress; enqueue it again to retry.
    pub fn run_next(
        ports: &mut Ports,
        store: &mut dyn ProjectStore,
        stop: &StopSignal,
        on_event: &mut dyn FnMut(JobEvent),
    ) -> Result<Option<QueueRun>, PortError> {
        let ids = store.load_queue()?;
        let Some(project_id) = ids.first().cloned() else {
            return Ok(None);
        };
        let result = run_job(&project_id, ports, store, stop, on_event);
        if !matches!(result, Ok(JobOutcome::Stopped { .. })) {
            let mut ids = store.load_queue()?;
            ids.retain(|id| *id != project_id);
            store.save_queue(&ids)?;
        }
        Ok(Some(QueueRun { project_id, result }))
    }
}
