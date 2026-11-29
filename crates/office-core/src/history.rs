//! Reversible command history shared by every editor.

use std::collections::VecDeque;

/// A reversible mutation of a document model.
///
/// Commands are applied through [`CommandHistory::execute`]. A command must
/// capture enough state in `undo` to restore the model exactly. `apply` may be
/// called more than once when a command is redone, so implementations must be
/// idempotent with respect to their stored before/after data.
pub trait Command<M> {
    fn label(&self) -> &'static str;
    fn apply(&mut self, model: &mut M);
    fn undo(&mut self, model: &mut M);
}

pub struct CommandHistory<M> {
    undo_stack: VecDeque<Box<dyn Command<M>>>,
    redo_stack: Vec<Box<dyn Command<M>>>,
    limit: usize,
}

impl<M> Default for CommandHistory<M> {
    fn default() -> Self {
        Self::new(200)
    }
}

impl<M> CommandHistory<M> {
    pub fn new(limit: usize) -> Self {
        Self {
            undo_stack: VecDeque::new(),
            redo_stack: Vec::new(),
            limit: limit.max(1),
        }
    }

    pub fn set_limit(&mut self, limit: usize) {
        self.limit = limit.max(1);
        while self.undo_stack.len() > self.limit {
            self.undo_stack.pop_front();
        }
    }

    pub fn limit(&self) -> usize {
        self.limit
    }

    /// Apply `command` and record it. The redo branch is discarded.
    pub fn execute(&mut self, model: &mut M, mut command: Box<dyn Command<M>>) {
        command.apply(model);
        self.undo_stack.push_back(command);
        while self.undo_stack.len() > self.limit {
            self.undo_stack.pop_front();
        }
        self.redo_stack.clear();
    }

    /// Record a command that was already applied to the model. Useful when an
    /// interaction (such as a drag) mutates the model live and is committed on
    /// mouse-up.
    pub fn push_applied(&mut self, command: Box<dyn Command<M>>) {
        self.undo_stack.push_back(command);
        while self.undo_stack.len() > self.limit {
            self.undo_stack.pop_front();
        }
        self.redo_stack.clear();
    }

    pub fn undo(&mut self, model: &mut M) -> Option<&'static str> {
        let mut command = self.undo_stack.pop_back()?;
        command.undo(model);
        let label = command.label();
        self.redo_stack.push(command);
        Some(label)
    }

    pub fn redo(&mut self, model: &mut M) -> Option<&'static str> {
        let mut command = self.redo_stack.pop()?;
        command.apply(model);
        let label = command.label();
        self.undo_stack.push_back(command);
        Some(label)
    }

    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    pub fn undo_label(&self) -> Option<&'static str> {
        self.undo_stack.back().map(|command| command.label())
    }

    pub fn redo_label(&self) -> Option<&'static str> {
        self.redo_stack.last().map(|command| command.label())
    }

    pub fn undo_len(&self) -> usize {
        self.undo_stack.len()
    }

    pub fn redo_len(&self) -> usize {
        self.redo_stack.len()
    }

    pub fn clear(&mut self) {
        self.undo_stack.clear();
        self.redo_stack.clear();
    }
}

/// A convenience command that swaps an entire clone of the model. Intended for
/// structural edits where a targeted inverse would be more code than the edit.
pub struct ReplaceModel<M: Clone> {
    label: &'static str,
    before: M,
    after: M,
}

impl<M: Clone> ReplaceModel<M> {
    pub fn new(label: &'static str, before: M, after: M) -> Self {
        Self {
            label,
            before,
            after,
        }
    }
}

impl<M: Clone> Command<M> for ReplaceModel<M> {
    fn label(&self) -> &'static str {
        self.label
    }

    fn apply(&mut self, model: &mut M) {
        *model = self.after.clone();
    }

    fn undo(&mut self, model: &mut M) {
        *model = self.before.clone();
    }
}

/// A tiny closure-backed command. Useful for view-local reversible changes
/// such as cell selection or page rotation.
pub struct FnCommand<M> {
    label: &'static str,
    apply: Box<dyn FnMut(&mut M)>,
    undo: Box<dyn FnMut(&mut M)>,
}

impl<M> FnCommand<M> {
    pub fn new(
        label: &'static str,
        apply: impl FnMut(&mut M) + 'static,
        undo: impl FnMut(&mut M) + 'static,
    ) -> Self {
        Self {
            label,
            apply: Box::new(apply),
            undo: Box::new(undo),
        }
    }
}

impl<M> Command<M> for FnCommand<M> {
    fn label(&self) -> &'static str {
        self.label
    }

    fn apply(&mut self, model: &mut M) {
        (self.apply)(model);
    }

    fn undo(&mut self, model: &mut M) {
        (self.undo)(model);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Add(i32);

    impl Command<Vec<i32>> for Add {
        fn label(&self) -> &'static str {
            "Add"
        }
        fn apply(&mut self, model: &mut Vec<i32>) {
            model.push(self.0);
        }
        fn undo(&mut self, model: &mut Vec<i32>) {
            model.pop();
        }
    }

    #[test]
    fn undo_redo_round_trip() {
        let mut history = CommandHistory::new(10);
        let mut model = Vec::new();
        history.execute(&mut model, Box::new(Add(1)));
        history.execute(&mut model, Box::new(Add(2)));
        assert_eq!(model, vec![1, 2]);
        assert_eq!(history.undo(&mut model), Some("Add"));
        assert_eq!(model, vec![1]);
        assert_eq!(history.redo(&mut model), Some("Add"));
        assert_eq!(model, vec![1, 2]);
    }

    #[test]
    fn limit_drops_oldest() {
        let mut history = CommandHistory::new(2);
        let mut model = Vec::new();
        for i in 0..5 {
            history.execute(&mut model, Box::new(Add(i)));
        }
        assert_eq!(history.undo_len(), 2);
    }
}
