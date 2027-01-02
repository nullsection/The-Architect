//! What agents and programs ask of the window: to start agents, and to reach them.

use super::*;

impl Architect {
    /// Does what the API asked for.
    pub(super) fn answer_requests(&mut self) {
        self.control
            .allowed
            .store(self.saved.control, Ordering::SeqCst);
        self.control.calls.store(self.saved.calls, Ordering::SeqCst);
        while let Ok(request) = self.requests.try_recv() {
            match request {
                Request::Start {
                    kind,
                    folder,
                    by,
                    reply,
                } => {
                    let _ = reply.send(self.start_for(kind, &folder, by));
                }
                Request::Reach(who, reply) => {
                    let _ = reply.send(self.reach(&who));
                }
            }
        }
    }

    /// Starts an agent for another one. The user's place stays as it is.
    fn start_for(
        &mut self,
        kind: Kind,
        folder: &Path,
        by: Option<SessionKey>,
    ) -> Result<u64, String> {
        if !self.saved.control {
            return Err("The user has just turned this off".into());
        }
        let sessions = &self.sessions;
        self.started_by
            .retain(|id, _| sessions.iter().any(|s| s.id == *id && !s.exited()));
        if self.started_by.len() >= MAX_STARTED {
            return Err(format!(
                "{MAX_STARTED} agents started by agents are open already. Ask the user to close some."
            ));
        }
        let launch = Launch {
            unchecked: self.saved.unchecked,
            resume: None,
            keep: self.keep,
        };
        let id = self.add(kind, folder, launch)?;
        self.started_by.insert(id, by);
        Ok(id)
    }

    fn reach(&self, who: &Who) -> Option<Reach> {
        let registry = lock(&self.registry).sessions.clone();
        let id = |s: &Session| {
            let info = registry.get(&s.key(&registry))?;
            info.session_id.clone()
        };
        let session = self.sessions.iter().find(|s| match who {
            Who::Own(own) => s.id == *own,
            Who::Session(name) => !s.exited() && id(s).as_ref() == Some(name),
        })?;
        Some(Reach {
            session: id(session),
            kind: session.kind,
            exited: session.exited(),
            input: session.input.clone(),
            read: session.prompt_reader(),
            guard: session.guard(&self.codex),
        })
    }

    /// Tells new Codex sessions about The Architect, once Codex knows them.
    pub(super) fn brief_new_ones(&mut self, registry: &Sessions) {
        for (key, session) in &keys(&self.sessions, registry) {
            let SessionKey::Codex(thread) = *key else {
                continue;
            };
            if self.unbriefed.remove(&session.id) {
                let (codex, problem) = (self.codex.clone(), self.command_problem.clone());
                std::thread::spawn(move || {
                    if let Err(e) = codex.brief(thread, BRIEFING.trim()) {
                        *lock(&problem) =
                            Some(format!("Codex was not told about The Architect. {e}"));
                    }
                });
            }
        }
    }
}
