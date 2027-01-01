//! Which notifications the system shows: a run that ended and a question of
//! pi, while the person is in another window. See `crate::notifications`.

use std::path::{Path, PathBuf};

use gpui::{Context, Entity};

use super::HubView;
use crate::chat::ChatView;
use crate::machine::{self, Link};
use crate::notifications::{self, Notification, Target};
use crate::settings::{Notifications, Settings};
use crate::{remote_path, sessions};

/// What a notification tells about a session.
enum News {
    /// What pi said last.
    Done(String),
    Failed(String),
    Asks(String),
}

impl HubView {
    fn wants(&self, question: bool, cx: &Context<Self>) -> bool {
        !self.window_active
            && match Settings::get(cx).notifications {
                Notifications::All => true,
                Notifications::Questions => question,
                Notifications::Off => false,
            }
    }

    pub(super) fn notify_about_chat(
        &self,
        chat: &Entity<ChatView>,
        question: bool,
        cx: &mut Context<Self>,
    ) {
        if !self.wants(question, cx) {
            return;
        }
        let chat = chat.read(cx);
        let news = if question {
            News::Asks(chat.question().unwrap_or_default())
        } else {
            match chat.outcome() {
                (text, false) => News::Done(text),
                (text, true) => News::Failed(text),
            }
        };
        self.notify_about(chat.workspace(), chat.session_file(), &chat.title(), news);
    }

    fn notify_about(&self, workspace: &Path, session: Option<&Path>, title: &str, news: News) {
        let project = self.project_name(workspace).unwrap_or_default();
        let project = project.as_ref();
        let sound = matches!(news, News::Asks(_));
        let (subtitle, body) = match news {
            News::Done(text) => (t!("notification-done", project = project), text),
            News::Failed(text) => (t!("notification-failed", project = project), text),
            News::Asks(text) => (t!("notification-asks", project = project), text),
        };
        notifications::show(Notification {
            title: sessions::one_line(title, 80),
            subtitle,
            body: notifications::line(&body),
            target: Target {
                workspace: workspace.display().to_string(),
                session: session.map(|session| session.display().to_string()),
            },
            sound,
        });
    }

    /// Sessions on another machine that have no tab here: pi goes on in them,
    /// and nobody else would tell. After a lost connection this also tells
    /// what ended meanwhile.
    pub(super) fn notify_about_sessions_elsewhere(&mut self, host: &str, cx: &mut Context<Self>) {
        let machine = machine::get(host);
        if machine.link() != Link::Connected {
            return;
        }
        let now = machine.activities();
        let before = self
            .activities_elsewhere
            .insert(host.to_string(), now.clone())
            .unwrap_or_default();
        for (session, was) in &before {
            let is = now.get(session).copied().unwrap_or_default();
            let asks = is.asks && !was.asks;
            let done = was.running && !is.running && !is.asks;
            if (asks || done) && self.wants(asks, cx) {
                let session = remote_path::join(host, session);
                self.notify_without_tab(&session, asks, cx);
            }
        }
    }

    fn notify_without_tab(&self, session: &Path, asks: bool, cx: &Context<Self>) {
        // A tab tells it itself, with what pi said.
        let open = self
            .open_chats()
            .iter()
            .any(|chat| chat.read(cx).session_file() == Some(session));
        if open {
            return;
        }
        let listed = self.workspaces.iter().find_map(|entry| {
            let listed = entry
                .sessions
                .iter()
                .find(|listed| listed.path == session)?;
            Some((entry.path.clone(), listed.title.to_string()))
        });
        let known = listed.or_else(|| {
            let left = self
                .left_sessions
                .iter()
                .find(|left| left.file == session)?;
            Some((left.workspace.clone(), left.title.clone()))
        });
        // Not of a project in the sidebar.
        let Some((workspace, title)) = known else {
            return;
        };
        let news = if asks {
            News::Asks(String::new())
        } else {
            News::Done(String::new())
        };
        self.notify_about(&workspace, Some(session), &title, news);
    }

    pub(super) fn notify_from_plugin(&self, plugin: &str, message: &str, cx: &Context<Self>) {
        if self.wants(true, cx) {
            notifications::show(Notification {
                title: sessions::one_line(plugin, 80),
                subtitle: String::new(),
                body: notifications::line(message),
                target: Target::default(),
                sound: false,
            });
        }
    }

    /// A notification was clicked: its session comes to the front. Only for
    /// projects in the sidebar, as the message may come from outside.
    pub fn open_notification(&mut self, target: Target, cx: &mut Context<Self>) {
        let workspace = PathBuf::from(target.workspace);
        let Some(session) = target.session.map(PathBuf::from) else {
            return;
        };
        if self.workspaces.iter().any(|entry| entry.path == workspace) {
            self.open_session(&workspace, session, cx);
        }
    }
}
