//! Explicit repository actions only. Each request owns one bounded mailbox.
//! Cancelled reads can finish after the dialog closes. Join them on their
//! completion wake, or synchronously at shutdown, without blocking the UI.
use super::*;
use crate::dialogs::libraries::{RepositoryRow, RepositoryStatus};
use slew_editor::i18n::{Language, current_language};
use slew_preferences::repository::remote_reference;
use slew_registry::{Error, Manifest, Progress, Transport};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
};

enum Request {
    Fetch(String),
    Download(Vec<(Identity, Remote)>),
}

enum Reply {
    Manifest(Arc<Manifest>),
    Verified(Downloads),
}

enum Message {
    Progress(Progress),
    Done(Result<Reply, String>),
}

struct Job {
    session_id: u64,
    serial: u64,
    cancel: Arc<AtomicBool>,
    messages: async_channel::Receiver<Message>,
    thread: JoinHandle<()>,
}

#[derive(Default)]
pub(in crate::files::loading) struct Jobs {
    jobs: Vec<Job>,
    pub(in crate::files::loading) wake: Option<Arc<dyn Fn() + Send + Sync>>,
    #[cfg(any(test, feature = "test-support"))]
    test_transport: Option<Transport>,
}

impl Drop for Jobs {
    fn drop(&mut self) {
        self.cancel();
        for job in self.jobs.drain(..) {
            let _ = job.thread.join();
        }
    }
}

impl Jobs {
    pub(in crate::files::loading) fn cancel(&self) {
        for job in &self.jobs {
            job.cancel.store(true, Ordering::Release);
        }
    }

    pub(in crate::files::loading) fn active(&self) -> bool {
        self.jobs
            .iter()
            .any(|job| !job.cancel.load(Ordering::Acquire))
    }

    pub(in crate::files::loading) fn ready(&self) -> bool {
        self.jobs.iter().any(|job| !job.messages.is_empty())
    }

    fn start(
        &mut self,
        session_id: u64,
        serial: u64,
        request: Request,
        language: Language,
    ) -> Result<(), String> {
        // Allow a replacement while the previous socket is still draining,
        // but bound the number of threads even under repeated cancellation.
        if self.jobs.len() >= 2 {
            return Err(tr("Previous requests are still stopping. Try again shortly.").into());
        }
        let (tx, messages) = async_channel::bounded(1);
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        let wake = self.wake.clone();
        #[cfg(any(test, feature = "test-support"))]
        let transport = self.test_transport.clone().unwrap_or_default();
        #[cfg(not(any(test, feature = "test-support")))]
        let transport = Transport::default();
        let thread = thread::Builder::new()
            .name("slew-repository".into())
            .spawn(move || {
                let send = |message| {
                    if matches!(tx.force_send(message), Ok(None))
                        && let Some(wake) = &wake
                    {
                        wake();
                    }
                };
                let reply = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    with_language(language, || {
                        // The initial network phase is shown on submit. Avoid
                        // waking the UI for each chunk while the label is unchanged.
                        let progress = |p| {
                            if matches!(p, Progress::Verifying | Progress::Publishing) {
                                send(Message::Progress(p));
                            }
                        };
                        match request {
                            Request::Fetch(reference) => slew_registry::fetch_manifest(
                                &reference, &transport, &flag, progress,
                            )
                            .map(|m| Reply::Manifest(Arc::new(m))),
                            Request::Download(items) => items
                                .into_iter()
                                .map(|(id, remote)| {
                                    slew_registry::download_entry(
                                        &remote.manifest,
                                        remote.index,
                                        &transport,
                                        &flag,
                                        progress,
                                    )
                                    .map(|bytes| (id, Arc::from(bytes)))
                                })
                                .collect::<Result<Downloads, _>>()
                                .map(Reply::Verified),
                        }
                        .map_err(message)
                    })
                }))
                .unwrap_or_else(|_| Err(language.translate("File operation failed").into()));
                send(Message::Done(reply));
            })
            .map_err(|e| e.to_string())?;
        self.jobs.push(Job {
            session_id,
            serial,
            cancel,
            messages,
            thread,
        });
        Ok(())
    }
}

fn message(error: Error) -> String {
    match error {
        Error::InvalidUrl => {
            tr("Enter owner/repo, owner/repo@tag or an HTTPS manifest URL.").into()
        }
        Error::UnsupportedKind(kind) => tf!(
            "Repository entry kind “{}” is unsupported.",
            crate::dialogs::settings::middle(&kind, 80)
        ),
        Error::RequiresAbi(abi) => tf!("Requires ABI {}.", abi),
        Error::RequiresSlew(version) => tf!("Requires Slew {} or later.", version),
        Error::Digest => tr("Plugin SHA-256 mismatch. Nothing was installed.").into(),
        Error::Plugin(reason) => tf!("Plugin verification failed. {}", tr(&reason)),
        Error::Install(InstallError::Conflict(path)) => {
            tf!("A different library already exists at {}.", path.display())
        }
        Error::Install(e) => tf!("Could not install library. {}", tr(&e.to_string())),
        Error::Cancelled => tr("Cancelled").into(),
        other => tf!("Repository request failed. {}", other),
    }
}

impl Files {
    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn allow_loopback_repositories(&mut self) {
        self.loading.remote.test_transport = Some(Transport::new(
            slew_registry::TransportPolicy::LocalAndLoopback,
        ));
    }

    pub(super) fn start_repository(&mut self, op: Op, w: &Workspace) -> Result<(), String> {
        let m = self.manager_mut();
        let op = if op == Op::Fetch {
            let reference = m.reference().to_owned();
            if reference.trim().is_empty() {
                return Err(message(Error::InvalidUrl));
            }
            let url = remote_reference(&reference);
            let i = m
                .repositories
                .iter()
                .position(|repo| {
                    repo.reference == reference
                        || (url.is_some() && remote_reference(&repo.reference) == url)
                })
                .unwrap_or_else(|| {
                    m.repositories.push(Repository::new(reference));
                    m.repositories.len() - 1
                });
            Op::RefreshRepository(i)
        } else {
            op
        };
        let (request, progress) = match op {
            Op::RefreshRepository(i) => (
                Request::Fetch(m.repositories.get(i).ok_or(CHANGED)?.reference.clone()),
                Progress::Manifest { received: 0 },
            ),
            Op::Confirm => {
                let total = m.pending.downloads.values().map(|r| r.entry().size).sum();
                if total > 64 * 1024 * 1024 {
                    return Err("Library size limit exceeded.".into());
                }
                (
                    Request::Download(m.pending.downloads.clone().into_iter().collect()),
                    Progress::Module {
                        received: 0,
                        expected: total,
                    },
                )
            }
            _ => return Err(CHANGED.into()),
        };
        m.remote_serial += 1;
        let (session_id, serial) = (m.stamp.session_id, m.remote_serial);
        m.notice = None;
        self.loading
            .remote
            .start(session_id, serial, request, w.language())?;
        let m = self.manager_mut();
        if let Op::RefreshRepository(i) = op {
            // A failed refresh must not leave an older manifest actionable.
            let repo = &mut m.repositories[i];
            repo.expanded = true;
            repo.busy = true;
            repo.error = None;
            repo.manifest = None;
            repo.rows = Default::default();
            m.select(Op::ToggleRepository(i));
            m.show(Page::Repositories);
        }
        m.busy = Some(Busy::Remote);
        m.progress = Some(progress);
        Ok(())
    }

    pub(in crate::files::loading) fn receive_repository(
        &mut self,
        w: &mut Workspace,
        sim: &mut impl Host,
    ) -> bool {
        let jobs = &mut self.loading.remote.jobs;
        let mut selected = None;
        let mut i = 0;
        while i < jobs.len() {
            let job = &jobs[i];
            let Ok(message) = job.messages.try_recv() else {
                i += 1;
                continue;
            };
            let current = !job.cancel.load(Ordering::Acquire)
                && matches!(&self.dialog, Some(Dialog::Libraries(m))
                    if m.stamp.session_id == job.session_id && m.remote_serial == job.serial && m.busy == Some(Busy::Remote));
            if matches!(message, Message::Done(_)) {
                let _ = jobs.swap_remove(i).thread.join();
            } else {
                i += 1;
            }
            if current {
                selected = Some(message);
            }
        }
        let Some(message) = selected else {
            return false;
        };
        let m = self.manager_mut();
        match message {
            Message::Progress(p) => m.progress = Some(p),
            Message::Done(result) => {
                m.busy = None;
                m.progress = None;
                let fetching = m.repositories.iter_mut().find(|repo| repo.busy);
                match result {
                    Ok(Reply::Manifest(manifest)) => {
                        let repo = fetching.expect("active manifest request");
                        repo.busy = false;
                        repo.manifest = Some(manifest);
                    }
                    Ok(Reply::Verified(downloads)) => {
                        if let Err(error) = self.validate_changes(downloads, false, w, sim) {
                            self.manager_error(tr(&error).into());
                        }
                        return true;
                    }
                    Err(error) => {
                        if let Some(repo) = fetching {
                            repo.busy = false;
                            // Parser diagnostics can quote untrusted manifest data.
                            repo.error = Some(crate::dialogs::settings::middle(&error, 1024));
                        } else {
                            m.error = Some(error);
                        }
                        return true;
                    }
                }
                self.refresh_manager(List::Repositories, None, w, sim);
            }
        }
        true
    }
}

pub(super) fn rows(
    stamp: Stamp,
    repository: usize,
    manifest: &Arc<Manifest>,
    store: &[Available],
) -> Arc<[RepositoryRow]> {
    manifest
        .entries()
        .iter()
        .enumerate()
        .map(|(index_in_manifest, entry)| {
            let installed = store.iter().find(|row| row.authority.origin == libraries::Origin::UserStore
                && row.error.is_none() && row.digest == entry.sha256
                && matches!(&row.identity,Some(Identity::Plugin(id, version)) if id == &entry.id && version == &entry.version))
                .map(|row| row.path.clone());
            let status = if let Err(error) = entry.compatibility() {
                RepositoryStatus::Incompatible(message(error))
            } else if installed.is_some() {
                RepositoryStatus::Installed
            } else if store
                .iter()
                .any(|row| matches!(&row.identity, Some(Identity::Plugin(id,_)) if id == &entry.id) || row.path.file_name().is_some_and(|name|name.eq_ignore_ascii_case(&entry.filename)))
            {
                RepositoryStatus::UpdateAvailable
            } else {
                RepositoryStatus::Available
            };
            let mut index = format!(
                "{} {} {} {}",
                entry.name, entry.id, entry.version, entry.filename
            );
            for lang in Language::ALL {
                index.push(' ');
                index.push_str(entry.localized_name(lang.code()));
            }
            RepositoryRow {
                remote: Remote { manifest: manifest.clone(), repository, index: index_in_manifest },
                token: RowToken::new(
                    stamp,
                    (repository, manifest.source(), &entry.id, &entry.version, &entry.sha256),
                ),
                name: entry.localized_name(current_language().code()).to_owned(),
                id: entry.id.clone(),
                version: entry.version.clone(),
                filename: entry.filename.clone(),
                size: entry.size,
                status,
                installed,
                index: index.to_lowercase(),
            }
        })
        .collect()
}
