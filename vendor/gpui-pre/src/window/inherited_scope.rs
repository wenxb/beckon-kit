use crate::{App, Window};
use smallvec::SmallVec;
use std::rc::Rc;

/// Drop guard that restores a window-inherited app scope when popped or unwound.
pub struct InheritedScopeGuard(Option<Box<dyn FnOnce()>>);

impl InheritedScopeGuard {
    /// Create a guard whose `restore` closure runs on drop.
    pub fn new(restore: impl FnOnce() + 'static) -> Self {
        Self(Some(Box::new(restore)))
    }
}

impl Drop for InheritedScopeGuard {
    fn drop(&mut self) {
        if let Some(restore) = self.0.take() {
            restore();
        }
    }
}

/// App-level scope carried across `gpui-fast` view splicing, deferred draws, and retained cache checks.
#[derive(Clone)]
pub struct InheritedScope {
    pub(crate) id: u64,
    enter: Rc<dyn Fn(&mut App) -> InheritedScopeGuard>,
}

impl InheritedScope {
    /// Construct a scope keyed by `id`, which identifies the effective state for retained invalidation.
    pub fn new(id: u64, enter: impl Fn(&mut App) -> InheritedScopeGuard + 'static) -> Self {
        Self {
            id,
            enter: Rc::new(enter),
        }
    }
}

pub(crate) struct ActiveInheritedScopes {
    previous_scopes: SmallVec<[InheritedScope; 2]>,
    guards: SmallVec<[InheritedScopeGuard; 2]>,
}

impl Drop for ActiveInheritedScopes {
    fn drop(&mut self) {
        // Pop guards in reverse push order so nested stacks unwind LIFO.
        while let Some(guard) = self.guards.pop() {
            drop(guard);
        }
    }
}

impl Window {
    /// Execute `f` while `scope` is active on `cx` and tracked across retained splices and deferred draws.
    pub fn with_inherited_scope<R>(
        &mut self,
        scope: InheritedScope,
        cx: &mut App,
        f: impl FnOnce(&mut Self, &mut App) -> R,
    ) -> R {
        struct Pop<'a>(&'a mut Window);
        impl Drop for Pop<'_> {
            fn drop(&mut self) {
                self.0.inherited_scopes.pop();
            }
        }
        let guard = (scope.enter)(cx);
        self.inherited_scopes.push(scope);
        let pop = Pop(self);
        let result = f(pop.0, cx);
        drop(pop);
        drop(guard);
        result
    }

    pub(crate) fn inherited_scope_ids(&self) -> SmallVec<[u64; 2]> {
        self.inherited_scopes.iter().map(|s| s.id).collect()
    }

    pub(crate) fn inherited_scopes_match(&self, recorded: &[u64]) -> bool {
        self.inherited_scopes.len() == recorded.len()
            && self
                .inherited_scopes
                .iter()
                .zip(recorded)
                .all(|(scope, id)| scope.id == *id)
    }

    pub(crate) fn enter_inherited_scopes(
        &mut self,
        scopes: &[InheritedScope],
        cx: &mut App,
    ) -> ActiveInheritedScopes {
        let mut guards = SmallVec::with_capacity(scopes.len());
        for scope in scopes {
            guards.push((scope.enter)(cx));
        }
        let previous_scopes = std::mem::replace(
            &mut self.inherited_scopes,
            scopes.iter().cloned().collect(),
        );
        ActiveInheritedScopes {
            previous_scopes,
            guards,
        }
    }

    pub(crate) fn leave_inherited_scopes(&mut self, mut active: ActiveInheritedScopes) {
        self.inherited_scopes = std::mem::take(&mut active.previous_scopes);
        while active.guards.pop().is_some() {}
    }

    pub(crate) fn with_inherited_scopes<R>(
        &mut self,
        scopes: &[InheritedScope],
        cx: &mut App,
        f: impl FnOnce(&mut Self, &mut App) -> R,
    ) -> R {
        if scopes.is_empty() && self.inherited_scopes.is_empty() {
            return f(self, cx);
        }
        let active = self.enter_inherited_scopes(scopes, cx);
        let result = f(self, cx);
        self.leave_inherited_scopes(active);
        result
    }
}
