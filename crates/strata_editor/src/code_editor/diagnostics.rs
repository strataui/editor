//! Live syntax and external diagnostics management, debounce, and background worker.

use super::CodeEditor;
use crate::diagnostics::{DiagnosticCollection, DiagnosticCounts, EditorDiagnostic};
#[cfg(feature = "builtin-syntax")]
use crate::syntax::{compute_structural_diagnostics_for_text, Language, SyntaxHighlighter};

#[cfg(feature = "builtin-syntax")]
struct DiagnosticsJob {
    revision: u64,
    language: Language,
    text: String,
    shutdown: bool,
}

#[cfg(feature = "builtin-syntax")]
struct DiagnosticsResult {
    revision: u64,
    diagnostics: Vec<crate::language::SyntaxDiagnostic>,
}

#[cfg(feature = "builtin-syntax")]
pub(super) struct SyntaxDiagnosticsWorker {
    pending: std::sync::Arc<(std::sync::Mutex<Option<DiagnosticsJob>>, std::sync::Condvar)>,
    result_rx: std::sync::mpsc::Receiver<DiagnosticsResult>,
}

#[cfg(feature = "builtin-syntax")]
impl SyntaxDiagnosticsWorker {
    fn spawn() -> Self {
        let pending: std::sync::Arc<(std::sync::Mutex<Option<DiagnosticsJob>>, std::sync::Condvar)> =
            std::sync::Arc::new((std::sync::Mutex::new(None), std::sync::Condvar::new()));
        let (result_tx, result_rx) = std::sync::mpsc::channel();
        let worker_pending = std::sync::Arc::clone(&pending);
        let _ = std::thread::Builder::new()
            .name("strata-editor-diag".to_string())
            .spawn(move || {
                let (lock, cvar) = &*worker_pending;
                loop {
                    let job = {
                        let mut guard = match lock.lock() {
                            Ok(g) => g,
                            Err(poisoned) => poisoned.into_inner(),
                        };
                        while guard.is_none() {
                            guard = match cvar.wait(guard) {
                                Ok(g) => g,
                                Err(poisoned) => poisoned.into_inner(),
                            };
                        }
                        guard.take()
                    };
                    let Some(job) = job else { continue };
                    if job.shutdown {
                        break;
                    }
                    let diagnostics =
                        compute_structural_diagnostics_for_text(job.language, &job.text);
                    if result_tx
                        .send(DiagnosticsResult {
                            revision: job.revision,
                            diagnostics,
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            });
        Self { pending, result_rx }
    }

    fn submit(&self, revision: u64, language: Language, text: String) {
        let (lock, cvar) = &*self.pending;
        let mut guard = match lock.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        *guard = Some(DiagnosticsJob {
            revision,
            language,
            text,
            shutdown: false,
        });
        cvar.notify_one();
    }

    fn try_drain_latest(&self) -> Option<DiagnosticsResult> {
        let mut latest = None;
        while let Ok(res) = self.result_rx.try_recv() {
            latest = Some(res);
        }
        latest
    }
}

#[cfg(feature = "builtin-syntax")]
impl Drop for SyntaxDiagnosticsWorker {
    fn drop(&mut self) {
        let (lock, cvar) = &*self.pending;
        if let Ok(mut guard) = lock.lock() {
            *guard = Some(DiagnosticsJob {
                revision: 0,
                language: Language::PlainText,
                text: String::new(),
                shutdown: true,
            });
            cvar.notify_one();
        }
    }
}

impl CodeEditor {
    /// Monotonic counter incremented **only** when document buffer text actually mutates.
    /// Non-mutating shortcuts (`Ctrl+F`, `Ctrl+H`, `Ctrl+A`, `Ctrl+C`, navigation, folding)
    /// leave `edit_revision()` unchanged so `on_change` callbacks never fire falsely.
    pub fn edit_revision(&self) -> u64 {
        self.edit_revision
    }

    /// Synchronizes live syntax diagnostics (immediately or deferred when debounced),
    /// invalidates cached folds, and refreshes open search results.
    pub(super) fn on_buffer_mutated(&mut self) {
        self.on_buffer_mutated_mode(true);
    }

    pub(super) fn on_buffer_mutated_mode(&mut self, force_immediate_diagnostics: bool) {
        self.folds_valid = false;
        if force_immediate_diagnostics || self.diagnostics_debounce.is_none() {
            self.diagnostics_dirty_revision = None;
            self.diagnostics_dirty_since = None;
            self.diagnostics_in_flight = false;
            self.diagnostics
                .set_syntax_diagnostics(self.syntax_provider.syntax_diagnostics(&self.buffer));
        } else {
            self.diagnostics_dirty_revision = Some(self.edit_revision);
            self.diagnostics_dirty_since = Some(std::time::Instant::now());
        }
        if self.search.is_open && !self.search.query.is_empty() {
            self.search.recompute_matches(&self.buffer);
        }
    }

    /// Configures debounce duration for incremental-edit syntax diagnostics (`None` = synchronous).
    pub fn set_diagnostics_debounce(&mut self, debounce: Option<std::time::Duration>) {
        self.diagnostics_debounce = debounce;
    }

    /// Returns the active incremental-edit diagnostics debounce duration, if any.
    pub fn diagnostics_debounce(&self) -> Option<std::time::Duration> {
        self.diagnostics_debounce
    }

    /// Returns `true` if debounced syntax diagnostics are waiting to be dispatched or in flight.
    pub fn has_pending_diagnostics(&self) -> bool {
        self.diagnostics_dirty_revision.is_some() || self.diagnostics_in_flight
    }

    /// Returns `true` if a background worker job is currently executing for the active revision.
    pub fn has_in_flight_diagnostics(&self) -> bool {
        self.diagnostics_in_flight
    }

    /// Polls debounced and background-worker syntax diagnostics against `Instant::now()`,
    /// returning `true` if diagnostic visual state changed.
    pub fn poll_diagnostics(&mut self) -> bool {
        self.poll_diagnostics_at(std::time::Instant::now())
    }

    /// Polls debounced and background-worker syntax diagnostics against an explicit `now` timestamp.
    pub fn poll_diagnostics_at(&mut self, now: std::time::Instant) -> bool {
        let mut changed = false;

        #[cfg(feature = "builtin-syntax")]
        if let Some(ref worker) = self.diagnostics_worker {
            if let Some(res) = worker.try_drain_latest() {
                if res.revision == self.edit_revision {
                    self.diagnostics_in_flight = false;
                    self.diagnostics.set_syntax_diagnostics(res.diagnostics);
                    changed = true;
                }
            }
        }

        if let (Some(dirty_rev), Some(since)) =
            (self.diagnostics_dirty_revision, self.diagnostics_dirty_since)
        {
            let delay = self.diagnostics_debounce.unwrap_or(std::time::Duration::ZERO);
            if now.saturating_duration_since(since) >= delay {
                self.diagnostics_dirty_revision = None;
                self.diagnostics_dirty_since = None;

                #[cfg(feature = "builtin-syntax")]
                {
                    if let Some(sh) = self
                        .syntax_provider
                        .as_any()
                        .and_then(|a| a.downcast_ref::<SyntaxHighlighter>())
                    {
                        if sh.tree().is_none()
                            && matches!(
                                sh.language(),
                                Language::Json | Language::XmlSdf | Language::Html
                            )
                        {
                            let lang = sh.language();
                            let text = self.buffer.to_text();
                            let worker = self
                                .diagnostics_worker
                                .get_or_insert_with(SyntaxDiagnosticsWorker::spawn);
                            self.diagnostics_in_flight = true;
                            worker.submit(dirty_rev, lang, text);
                            return changed;
                        }
                    }
                }

                self.diagnostics
                    .set_syntax_diagnostics(self.syntax_provider.syntax_diagnostics(&self.buffer));
                changed = true;
            }
        }

        changed
    }

    /// Evaluates syntax diagnostics synchronously right now and clears any pending debounce state.
    pub fn flush_syntax_diagnostics(&mut self) {
        self.diagnostics_dirty_revision = None;
        self.diagnostics_dirty_since = None;
        self.diagnostics_in_flight = false;
        self.diagnostics
            .set_syntax_diagnostics(self.syntax_provider.syntax_diagnostics(&self.buffer));
    }

    /// Blocks up to `timeout` waiting for an in-flight background worker diagnostic result
    /// matching the current `edit_revision`. Intended for tests.
    #[cfg(feature = "builtin-syntax")]
    pub fn wait_for_background_diagnostics(&mut self, timeout: std::time::Duration) -> bool {
        let deadline = std::time::Instant::now() + timeout;
        loop {
            if self.poll_diagnostics() {
                return true;
            }
            if std::time::Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }

    /// Accesses the diagnostics collection (live syntax + external LSP diagnostics).
    pub fn diagnostics(&self) -> &DiagnosticCollection {
        &self.diagnostics
    }

    /// Monotonic revision of the diagnostics collection (bumped on every change).
    pub fn diagnostics_revision(&self) -> u64 {
        self.diagnostics.revision()
    }

    /// Mutably accesses the diagnostics collection (live syntax + external LSP diagnostics).
    pub fn diagnostics_mut(&mut self) -> &mut DiagnosticCollection {
        &mut self.diagnostics
    }

    /// Replaces external/LSP diagnostics while preserving live syntax diagnostics.
    pub fn set_external_diagnostics(&mut self, diagnostics: Vec<EditorDiagnostic>) {
        self.diagnostics.set_external(diagnostics);
    }

    /// Clears external/LSP diagnostics.
    pub fn clear_external_diagnostics(&mut self) {
        self.diagnostics.clear_external();
    }

    /// Returns diagnostic severity counts for status bars and badges.
    pub fn diagnostic_counts(&self) -> DiagnosticCounts {
        self.diagnostics.counts()
    }
}
