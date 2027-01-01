//! The page of a pi setup or of pi in one project: its extensions, skills and
//! prompt templates with switches. Opened from Settings → pi setups and from
//! the menu of a project. See `crate::pi_config`.

use std::path::PathBuf;

use gpui::{
    AnyElement, App, Context, ElementId, Entity, FontWeight, ScrollHandle, SharedString,
    Subscription, Task, Window, div, px,
};

use super::{HubView, InstallationState, OpenSettings, Reload};
use crate::pi_config::{self, Change, Config, Item, Kind, Source};
use crate::setups::SetupKey;
use crate::text_input::TextInput;
use crate::ui::prelude::*;
use crate::{remote_path, sessions};

enum State {
    /// pi is asked for the list.
    Loading,
    Ready(Config),
    Failed(String),
}

pub(super) struct ConfigPage {
    setup: SetupKey,
    /// `None` for the setup itself.
    project: Option<PathBuf>,
    state: State,
    /// Shown already and not given to pi yet.
    pending: Vec<Change>,
    saving: bool,
    /// Why the last change is not in the files.
    problem: Option<String>,
    /// Something changed that open sessions do not know.
    stale: bool,
    search: Entity<TextInput>,
    scroll: ScrollHandle,
    _search: Subscription,
    _task: Task<()>,
}

/// What a section lists.
#[derive(Clone, Copy, PartialEq)]
enum Section {
    Builtin,
    Of(Kind),
}

impl Section {
    const ALL: [Self; 4] = [
        Self::Builtin,
        Self::Of(Kind::Extensions),
        Self::Of(Kind::Skills),
        Self::Of(Kind::Prompts),
    ];

    fn has(self, item: &Item) -> bool {
        match self {
            Self::Builtin => item.source == Source::Builtin,
            Self::Of(kind) => item.source != Source::Builtin && item.kind == kind,
        }
    }

    fn title(self) -> String {
        match self {
            Self::Builtin => t!("config-builtin"),
            Self::Of(Kind::Extensions) => t!("config-extensions"),
            Self::Of(Kind::Skills) => t!("config-skills"),
            Self::Of(Kind::Prompts) => t!("config-prompts"),
        }
    }
}

/// The name of an item and the line under it.
fn describe(item: &Item, near: Option<&PathBuf>) -> (String, String) {
    match item.source {
        Source::Builtin => match item.name.as_str() {
            "mcp" => ("MCP".into(), t!("config-about-mcp")),
            "codemode" => ("Code mode".into(), t!("config-about-codemode")),
            "tool-search" => ("Tool search".into(), t!("config-about-tool-search")),
            "llama.cpp" => ("llama.cpp".into(), t!("config-about-llama")),
            _ => (item.name.clone(), String::new()),
        },
        Source::Package => (
            item.name.clone(),
            t!("config-package", name = item.from.as_str()),
        ),
        Source::Folder => {
            let folder = PathBuf::from(&item.from);
            let folder = near.map_or(folder.clone(), |near| remote_path::beside(near, &folder));
            (item.name.clone(), sessions::display_path(&folder))
        }
    }
}

fn matches(item: &Item, query: &str) -> bool {
    let (name, about) = describe(item, None);
    [&name, &item.name, &about, &item.from]
        .iter()
        .any(|text| text.to_lowercase().contains(query))
}

impl HubView {
    /// Shows the page of a setup, or of pi in `project`, in the Settings tab.
    pub(super) fn open_config(
        &mut self,
        setup: SetupKey,
        project: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_settings(&OpenSettings, window, cx);
        let search = cx.new(|cx| TextInput::single_line(t!("config-search"), cx));
        let Some(page) = &mut self.settings_page else {
            return;
        };
        page.config = Some(ConfigPage {
            setup,
            project,
            state: State::Loading,
            pending: Vec::new(),
            saving: false,
            problem: None,
            stale: false,
            _search: cx.observe(&search, |_, _, cx| cx.notify()),
            search,
            scroll: ScrollHandle::new(),
            _task: Task::ready(()),
        });
        self.ask_config(false, cx);
        cx.notify();
    }

    fn close_config(&mut self, cx: &mut Context<Self>) {
        if let Some(page) = &mut self.settings_page {
            // Changes pi has not written yet go on without the page.
            if let Some(config) = page.config.take()
                && config.saving
            {
                config._task.detach();
            }
        }
        cx.notify();
    }

    pub(super) fn config_is_loading(&self) -> bool {
        let page = self.settings_page.as_ref();
        page.and_then(|page| page.config.as_ref())
            .is_some_and(|page| matches!(page.state, State::Loading))
    }

    fn config_page(&mut self) -> Option<&mut ConfigPage> {
        self.settings_page.as_mut()?.config.as_mut()
    }

    /// Gives pi the waiting changes and takes its list. Called again until
    /// nothing waits, so quick clicks end up in one call.
    fn ask_config(&mut self, trust: bool, cx: &mut Context<Self>) {
        let Some(page) = self.config_page() else {
            return;
        };
        let (setup, project) = (page.setup.clone(), page.project.clone());
        let installation = match self.installation_of(&setup) {
            InstallationState::Ready(installation) => installation.clone(),
            InstallationState::Checking => {
                // Asked again by the next check of pi, see `config_pi_checked`.
                return;
            }
            InstallationState::Failed(error) => {
                let error = error.to_string();
                if let Some(page) = self.config_page() {
                    page.state = State::Failed(error);
                }
                return;
            }
        };
        let Some(page) = self.config_page() else {
            return;
        };
        let changes = std::mem::take(&mut page.pending);
        let saves = !changes.is_empty();
        page.saving = saves;
        let asked = cx.background_spawn({
            let project = project.clone();
            async move { pi_config::run(&installation, project.as_deref(), &changes, trust) }
        });
        page._task = cx.spawn(async move |this, cx| {
            let answer = asked.await;
            this.update(cx, |this, cx| {
                let Some(page) = this.config_page() else {
                    return;
                };
                // The page shows something else by now.
                if (&page.setup, &page.project) != (&setup, &project) {
                    return;
                }
                page.saving = false;
                page.stale |= answer.is_ok() && (saves || trust);
                match answer {
                    // The list does not have the clicks made meanwhile.
                    Ok(_) if !page.pending.is_empty() => this.ask_config(false, cx),
                    Ok(config) => page.state = State::Ready(config),
                    Err(error) if matches!(page.state, State::Ready(_)) => {
                        // Back to what the files say.
                        page.problem = Some(error);
                        page.pending.clear();
                        page.state = State::Loading;
                        this.ask_config(false, cx);
                    }
                    Err(error) => page.state = State::Failed(error),
                }
                cx.notify();
            })
            .ok();
        });
    }

    /// pi of a setup was found or is gone: the page waited for it.
    pub(super) fn config_pi_checked(&mut self, key: &SetupKey, cx: &mut Context<Self>) {
        let waits = self.config_page().is_some_and(|page| {
            page.setup == *key && !page.saving && !matches!(page.state, State::Ready(_))
        });
        if waits {
            self.ask_config(false, cx);
        }
    }

    fn change_config(&mut self, item: &Item, value: Option<bool>, cx: &mut Context<Self>) {
        let Some(page) = self.config_page() else {
            return;
        };
        let State::Ready(config) = &mut page.state else {
            return;
        };
        let change = Change {
            kind: item.kind,
            path: item.path.clone(),
            value,
        };
        config.apply(&change, page.project.is_some());
        page.pending
            .retain(|other| (other.kind, &other.path) != (change.kind, &change.path));
        page.pending.push(change);
        page.problem = None;
        if !page.saving {
            self.ask_config(false, cx);
        }
        cx.notify();
    }

    /// How many open sessions run with what was before.
    fn stale_sessions(&self, page: &ConfigPage, cx: &App) -> usize {
        if !page.stale {
            return 0;
        }
        self.open_chats()
            .iter()
            .filter(|chat| {
                let workspace = chat.read(cx).workspace();
                match &page.project {
                    Some(project) => project == workspace,
                    None => self.setup_key(workspace, cx) == page.setup,
                }
            })
            .count()
    }

    pub(super) fn render_config_page(
        &self,
        page: &ConfigPage,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = cx.theme().colors.clone();
        let setup_name = Self::setup_label(&page.setup);
        let host = crate::settings::Settings::get(cx)
            .remote_setups
            .iter()
            .find(|setup| Some(&setup.name) == page.setup.as_ref())
            .and_then(|setup| setup.launch.host.clone());
        // Paths in pi's answer are those of its machine.
        let here = |path: &std::path::Path| match &host {
            Some(host) => remote_path::join(host, path),
            None => path.to_path_buf(),
        };
        let config = match &page.state {
            State::Ready(config) => Some(config),
            _ => None,
        };
        let (crumb, title, about) = match &page.project {
            Some(project) => {
                let name = self.project_name(project).unwrap_or_default();
                (
                    name.clone(),
                    t!("config-project-title", project = name.as_ref()),
                    t!("config-project-about", setup = setup_name.as_ref()),
                )
            }
            None => (
                setup_name.clone(),
                t!("config-setup-title", setup = setup_name.as_ref()),
                config.map_or_else(String::new, |config| {
                    t!(
                        "config-setup-about",
                        folder = sessions::display_path(&here(&config.agent_dir))
                    )
                }),
            ),
        };
        let file = |id: &'static str, file: &pi_config::ConfigFile, cx: &mut Context<Self>| {
            let path = here(&file.path);
            let project = page.project.clone();
            file.exists.then(|| {
                Button::new(id, id)
                    .icon(IconName::File)
                    .style(ButtonStyle::Filled)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.open_file(path.clone(), project.clone(), cx)
                    }))
            })
        };
        let header = v_flex()
            .gap(px(8.))
            .child(
                h_flex()
                    .gap(px(4.))
                    .child(
                        div()
                            .id("config-back")
                            .cursor_pointer()
                            .child(
                                Label::new(t!("settings-title"))
                                    .size(LabelSize::Small)
                                    .color(Color::Accent),
                            )
                            .on_click(cx.listener(|this, _, _, cx| this.close_config(cx))),
                    )
                    .child(
                        Icon::new(IconName::ChevronRight)
                            .size(IconSize::XSmall)
                            .color(Color::Muted),
                    )
                    .child(
                        Label::new(crumb)
                            .size(LabelSize::Small)
                            .color(Color::Muted)
                            .truncate(),
                    ),
            )
            .child(
                h_flex()
                    .gap(px(8.))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w(px(0.))
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_size(ui_px(20., cx))
                                    .line_height(ui_px(28., cx))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(title),
                            )
                            .child(Label::new(about).size(LabelSize::Small).color(Color::Muted)),
                    )
                    .children(config.and_then(|config| file("settings.json", &config.settings, cx)))
                    .children(
                        config
                            .filter(|_| page.project.is_none())
                            .and_then(|config| file("models.json", &config.models, cx)),
                    ),
            );

        let bar = |icon: IconName, color: Color, text: String, button: Option<Button>| {
            h_flex()
                .mt(px(10.))
                .px(px(12.))
                .py(px(7.))
                .gap(px(8.))
                .rounded(px(6.))
                .border_1()
                .border_color(colors.border)
                .bg(colors.element_background)
                .child(Icon::new(icon).size(IconSize::XSmall).color(color))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .child(Label::new(text).size(LabelSize::Small)),
                )
                .children(button)
        };
        let stale = self.stale_sessions(page, cx);
        let stale_bar = (stale > 0).then(|| {
            let reload = match &page.project {
                Some(project) => Reload::Project(project.clone()),
                None => Reload::Setup(page.setup.clone()),
            };
            let button = Button::new("config-reload", t!("config-reload", count = stale))
                .icon(IconName::Refresh)
                .style(ButtonStyle::Filled)
                // pi would read the files before the next change is in them.
                .disabled(page.saving)
                .on_click(cx.listener(move |this, _, window, cx| {
                    if let Some(page) = this.config_page() {
                        page.stale = false;
                    }
                    this.reload(reload.clone(), window, cx);
                }));
            bar(
                IconName::Info,
                Color::Accent,
                t!("config-stale"),
                Some(button),
            )
        });
        let problem_bar = page.problem.as_ref().map(|error| {
            bar(
                IconName::Warning,
                Color::Warning,
                t!("config-not-saved", error = error.as_str()),
                None,
            )
        });
        let untrusted = page.project.is_some() && config.is_some_and(|config| !config.trusted);
        let trust_bar = untrusted.then(|| {
            let button = Button::new("config-trust", t!("config-trust"))
                .style(ButtonStyle::Filled)
                .on_click(cx.listener(|this, _, _, cx| this.ask_config(true, cx)));
            bar(
                IconName::Warning,
                Color::Warning,
                t!("config-untrusted"),
                Some(button),
            )
        });

        let query = page.search.read(cx).text().trim().to_lowercase();
        let search = h_flex()
            .mt(px(14.))
            .pl(px(10.))
            .rounded(px(6.))
            .border_1()
            .border_color(colors.border)
            .bg(colors.editor_background)
            .child(
                Icon::new(IconName::Search)
                    .size(IconSize::XSmall)
                    .color(Color::Muted),
            )
            .child(div().flex_1().min_w(px(0.)).child(page.search.clone()));

        let body: Vec<AnyElement> = match &page.state {
            State::Loading => vec![
                h_flex()
                    .pt(px(28.))
                    .gap(px(8.))
                    .child(Spinner::new().size(IconSize::Small).color(Color::Muted))
                    .child(LoadingLabel::new(t!("config-loading")))
                    .into_any_element(),
            ],
            State::Failed(error) => vec![
                bar(
                    IconName::Warning,
                    Color::Warning,
                    t!("config-failed", error = error.as_str()),
                    Some(
                        Button::new("config-again", t!("setup-check-again"))
                            .style(ButtonStyle::Filled)
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(page) = this.config_page() {
                                    page.state = State::Loading;
                                }
                                this.ask_config(false, cx);
                                cx.notify();
                            })),
                    ),
                )
                .into_any_element(),
            ],
            State::Ready(config) => {
                let sections: Vec<AnyElement> = Section::ALL
                    .into_iter()
                    .filter_map(|section| {
                        self.render_config_section(page, config, section, &query, untrusted, cx)
                    })
                    .collect();
                if sections.is_empty() {
                    vec![
                        div()
                            .pt(px(28.))
                            .child(Label::new(t!("config-nothing-found")).color(Color::Muted))
                            .into_any_element(),
                    ]
                } else {
                    sections
                }
            }
        };

        let list = div()
            .relative()
            .flex_1()
            .min_h(px(0.))
            .flex()
            .justify_center()
            .child(
                v_flex()
                    .id("config-page")
                    .track_scroll(&page.scroll)
                    .overflow_y_scroll()
                    .w_full()
                    .max_w(px(760.))
                    .px(px(32.))
                    .py(px(20.))
                    .child(header)
                    .child(search)
                    .children(trust_bar)
                    .children(body),
            )
            .child(Scrollbar::new("config-scrollbar", page.scroll.clone()));
        // Under the list: a bar that comes above it would move the rows away
        // from the pointer between two clicks.
        let bars = (problem_bar.is_some() || stale_bar.is_some()).then(|| {
            div().flex_none().flex().justify_center().child(
                v_flex()
                    .w_full()
                    .max_w(px(760.))
                    .px(px(32.))
                    .pb(px(12.))
                    .children(problem_bar)
                    .children(stale_bar),
            )
        });
        v_flex()
            .flex_1()
            .min_h(px(0.))
            .child(list)
            .children(bars)
            .into_any_element()
    }

    fn render_config_section(
        &self,
        page: &ConfigPage,
        config: &Config,
        section: Section,
        query: &str,
        locked: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let colors = cx.theme().colors.clone();
        let items: Vec<&Item> = config
            .items
            .iter()
            .filter(|item| section.has(item))
            .collect();
        let on = items.iter().filter(|item| item.enabled).count();
        let total = items.len();
        let rows: Vec<AnyElement> = items
            .into_iter()
            .filter(|item| query.is_empty() || matches(item, query))
            .map(|item| {
                let (name, about) = describe(item, page.project.as_ref());
                let about = match (&page.project, item.setup) {
                    (Some(_), None) => t!("config-only-here", folder = about),
                    _ => about,
                };
                let control = match (&page.project, item.setup) {
                    (Some(_), Some(setup)) => self.render_config_choice(item, setup, locked, cx),
                    _ => {
                        let item = item.clone();
                        switch(
                            SharedString::from(format!("config:{}", item.path)),
                            item.enabled,
                            cx,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.change_config(&item, Some(!item.enabled), cx)
                        }))
                        .into_any_element()
                    }
                };
                h_flex()
                    .gap(px(24.))
                    .py(px(9.))
                    .border_b_1()
                    .border_color(colors.border_variant)
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w(px(120.))
                            .gap(px(1.))
                            .child(Label::new(name))
                            .when(!about.is_empty(), |this| {
                                this.child(
                                    Label::new(about).size(LabelSize::Small).color(Color::Muted),
                                )
                            }),
                    )
                    .child(div().flex_none().child(control))
                    .into_any_element()
            })
            .collect();
        if rows.is_empty() {
            return None;
        }
        Some(
            v_flex()
                .pt(px(20.))
                .gap(px(8.))
                .child(
                    h_flex()
                        .gap(px(8.))
                        .child(Label::new(section.title()).weight(FontWeight::SEMIBOLD))
                        .child(
                            Label::new(t!("config-count", on = on, total = total))
                                .size(LabelSize::Small)
                                .color(Color::Muted),
                        ),
                )
                .child(
                    div()
                        .rounded(px(10.))
                        .border_1()
                        .border_color(colors.border)
                        .bg(colors.panel_background)
                        .overflow_hidden()
                        // The line under the last row falls on the frame.
                        .child(v_flex().px(px(16.)).mb(px(-1.)).children(rows)),
                )
                .into_any_element(),
        )
    }

    /// As in the setup, on or off: what a project says about an item that the
    /// setup has.
    fn render_config_choice(
        &self,
        item: &Item,
        setup: bool,
        locked: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = cx.theme().colors.clone();
        let inherited = if setup {
            t!("config-as-setup-on")
        } else {
            t!("config-as-setup-off")
        };
        let options = [
            (None, inherited),
            (Some(true), t!("config-on")),
            (Some(false), t!("config-off")),
        ];
        h_flex()
            .p(px(2.))
            .gap(px(2.))
            .rounded(px(7.))
            .border_1()
            .border_color(colors.border_variant)
            .bg(colors.element_background)
            .when(locked, |this| this.opacity(0.45))
            .children(options.into_iter().map(|(value, label)| {
                let selected = item.own == value;
                let clicked = item.clone();
                div()
                    .id(ElementId::Name(
                        format!("config:{}:{value:?}", item.path).into(),
                    ))
                    .h(ui_px(24., cx))
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .rounded(px(5.))
                    .border_1()
                    .when(selected, |this| {
                        this.bg(colors.elevated_surface_background)
                            .border_color(colors.border)
                    })
                    .when(!selected, |this| {
                        this.border_color(gpui::transparent_black())
                    })
                    .when(!locked, |this| {
                        this.cursor_pointer()
                            .when(!selected, |this| {
                                this.hover(|style| style.bg(colors.ghost_element_hover))
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.change_config(&clicked, value, cx)
                            }))
                    })
                    .child(Label::new(label).size(LabelSize::Small).color(if selected {
                        Color::Default
                    } else {
                        Color::Muted
                    }))
            }))
            .into_any_element()
    }

    /// The button on a setup in Settings.
    pub(super) fn config_button(&self, setup: SetupKey, cx: &mut Context<Self>) -> Button {
        let id = format!("config-of:{}", Self::setup_label(&setup));
        Button::new(SharedString::from(id), t!("config-open"))
            .icon(IconName::Settings)
            .on_click(cx.listener(move |this, _, window, cx| {
                this.open_config(setup.clone(), None, window, cx)
            }))
    }
}
