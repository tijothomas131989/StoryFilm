//! The list of steps on screen, as plain data. Kept free of Slint so it can
//! be tested on the build server.

use storyfilm_application::JobEvent;
use storyfilm_domain::{Progress, Step};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowState {
    Waiting = 0,
    Running = 1,
    Done = 2,
    SavedEarlier = 3,
    Failed = 4,
    Stopped = 5,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub step: Step,
    pub state: RowState,
    pub detail: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Board {
    pub rows: Vec<Row>,
}

impl Default for Board {
    fn default() -> Self {
        Self::new()
    }
}

impl Board {
    pub fn new() -> Self {
        Self {
            rows: Step::ALL
                .into_iter()
                .map(|step| Row {
                    step,
                    state: RowState::Waiting,
                    detail: "waiting".into(),
                })
                .collect(),
        }
    }

    /// Shows what an earlier run already saved.
    pub fn from_progress(progress: &Progress) -> Self {
        let mut board = Self::new();
        for row in &mut board.rows {
            if progress.is_done(row.step) {
                row.state = RowState::SavedEarlier;
                row.detail = "saved earlier".into();
            } else if progress.shots_done(row.step) > 0 {
                row.detail = format!("{} shots saved earlier", progress.shots_done(row.step));
            }
        }
        board
    }

    fn row(&mut self, step: Step) -> &mut Row {
        let i = Step::ALL.iter().position(|s| *s == step).unwrap_or(0);
        &mut self.rows[i]
    }

    pub fn apply(&mut self, event: &JobEvent) {
        match event {
            JobEvent::Started(step) => {
                let row = self.row(*step);
                row.state = RowState::Running;
                row.detail = "working…".into();
            }
            JobEvent::Skipped(step) => {
                let row = self.row(*step);
                row.state = RowState::SavedEarlier;
                row.detail = "saved earlier, skipped".into();
            }
            JobEvent::Progress { step, done, total } => {
                let row = self.row(*step);
                row.state = RowState::Running;
                row.detail = format!("shot {done} of {total}");
            }
            JobEvent::Retrying { step, attempt, .. } => {
                self.row(*step).detail =
                    format!("model answer was wrong, asking again (try {attempt})");
            }
            JobEvent::Note { step, text } => {
                self.row(*step).detail = text.clone();
            }
            JobEvent::Finished { step, note } => {
                let row = self.row(*step);
                row.state = RowState::Done;
                row.detail = note.clone();
            }
            JobEvent::Stopped(step) => {
                let row = self.row(*step);
                row.state = RowState::Stopped;
                row.detail = "stopped. Press Run to carry on.".into();
            }
            JobEvent::Failed { step, message } => {
                let row = self.row(*step);
                row.state = RowState::Failed;
                row.detail = message.clone();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_move_rows_along() {
        let mut b = Board::new();
        b.apply(&JobEvent::Skipped(Step::ProbeDevice));
        b.apply(&JobEvent::Started(Step::Narrate));
        b.apply(&JobEvent::Progress {
            step: Step::Narrate,
            done: 2,
            total: 6,
        });
        assert_eq!(b.rows[0].state, RowState::SavedEarlier);
        assert_eq!(b.rows[5].state, RowState::Running);
        assert_eq!(b.rows[5].detail, "shot 2 of 6");
        b.apply(&JobEvent::Stopped(Step::Narrate));
        assert_eq!(b.rows[5].state, RowState::Stopped);
        b.apply(&JobEvent::Failed {
            step: Step::JoinVideo,
            message: "boom".into(),
        });
        assert_eq!(b.rows[9].state, RowState::Failed);
        assert_eq!(b.rows[9].detail, "boom");
    }

    #[test]
    fn earlier_progress_is_shown() {
        let mut p = Progress::default();
        p.mark_done(Step::ProbeDevice);
        p.mark_shot_done(Step::PaintImages, 1);
        let b = Board::from_progress(&p);
        assert_eq!(b.rows[0].state, RowState::SavedEarlier);
        assert_eq!(b.rows[6].detail, "1 shots saved earlier");
        assert_eq!(b.rows[6].state, RowState::Waiting);
    }
}
