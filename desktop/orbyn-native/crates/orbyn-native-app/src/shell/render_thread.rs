//! Thread route rendering helper composing `TeamCollabStrip`, `ThreadCanvas`,
//! `MultiProviderComposer`, and the collapsible `InspectorShell`.

use std::rc::Rc;

use gpui::{AnyElement, App, Context, IntoElement, ParentElement, Styled, div, px};
use orbyn_native_ui::{OrbynThemeContext, TeamCollabStrip, ToastTone, to_gpui_hsla};

use crate::shell::{AppRoute, OrbynShellView};
use crate::thread::{
    ApprovalState, InspectorShell, InspectorTab, MultiProviderComposer, OpenFileTarget,
    ThreadCanvas,
};

impl OrbynShellView {
    pub(crate) fn render_thread_workspace(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = OrbynThemeContext::read(cx).clone();
        let c = theme.tokens.colors;
        let t = theme.tokens.typography;

        let has_selected_thread = self.state.sidebar.selected_thread_id.is_some();
        let messages = if has_selected_thread {
            self.state.thread_messages.clone()
        } else {
            Vec::new()
        };
        let approvals = if has_selected_thread {
            self.state.thread_approvals.clone()
        } else {
            Vec::new()
        };

        let pending_approvals = approvals
            .iter()
            .filter(|a| a.state == ApprovalState::Pending)
            .count();

        let entity_strip = cx.entity().downgrade();
        let collab_strip = TeamCollabStrip::new("shell-team-collab-strip")
            .members(self.state.collab_members.clone())
            .handoffs(self.state.handoff_arcs.clone())
            .pending_approvals(pending_approvals)
            .on_select(Rc::new(move |member_id, _window, app: &mut App| {
                let member = member_id.to_owned();
                let _ = entity_strip.update(app, |view, cx| {
                    view.state.navigate(AppRoute::Crew);
                    view.state
                        .push_toast(ToastTone::Info, format!("Peeking {member} in Living Crew"));
                    cx.notify();
                });
            }));

        let entity_open_file = cx.entity().downgrade();
        let entity_approval = cx.entity().downgrade();
        let canvas = ThreadCanvas::new("shell-thread-canvas")
            .messages(messages)
            .approvals(approvals)
            .on_open_file(Rc::new(
                move |target: &OpenFileTarget, _window, app: &mut App| {
                    let target = target.clone();
                    let _ = entity_open_file.update(app, |view, cx| {
                        view.open_file_target(&target, cx);
                    });
                },
            ))
            .on_approval(Rc::new(
                move |id: &str, approved: bool, _w, app: &mut App| {
                    let id_owned = id.to_owned();
                    let _ = entity_approval.update(app, |view, cx| {
                        let decided_title = view
                            .state
                            .thread_approvals
                            .iter_mut()
                            .find(|a| a.id.as_ref() == id_owned)
                            .and_then(|card| {
                                card.apply_decision(approved).then(|| card.title.clone())
                            });
                        if let Some(title) = decided_title {
                            let (verb, tone) = if approved {
                                ("Approved", ToastTone::Success)
                            } else {
                                ("Denied", ToastTone::Warning)
                            };
                            view.state.push_toast(tone, format!("{verb}: {title}"));
                            cx.notify();
                        }
                    });
                },
            ));

        let entity_menu = cx.entity().downgrade();
        let entity_model = cx.entity().downgrade();
        let entity_effort = cx.entity().downgrade();
        let entity_send = cx.entity().downgrade();
        let entity_stop = cx.entity().downgrade();
        let composer = MultiProviderComposer::new("shell-composer", self.state.composer.clone())
            .on_toggle_model_menu(Rc::new(move |open, _w, app: &mut App| {
                let _ = entity_menu.update(app, |view, cx| {
                    view.state.composer.model_menu_open = open;
                    cx.notify();
                });
            }))
            .on_select_model(Rc::new(move |provider, model_id, _w, app: &mut App| {
                let mid = model_id.clone();
                let _ = entity_model.update(app, |view, cx| {
                    view.state.composer.select_model(provider, mid);
                    cx.notify();
                });
            }))
            .on_select_effort(Rc::new(move |effort, _w, app: &mut App| {
                let _ = entity_effort.update(app, |view, cx| {
                    view.state.composer.set_effort(effort);
                    cx.notify();
                });
            }))
            .on_send(Rc::new(move |_w, app: &mut App| {
                let _ = entity_send.update(app, |view, cx| {
                    view.state.composer.streaming = true;
                    view.state.push_toast(ToastTone::Info, "Dispatched prompt");
                    cx.notify();
                });
            }))
            .on_stop(Rc::new(move |_w, app: &mut App| {
                let _ = entity_stop.update(app, |view, cx| {
                    view.state.composer.streaming = false;
                    cx.notify();
                });
            }));

        let entity_insp_mode = cx.entity().downgrade();
        let entity_insp_tab = cx.entity().downgrade();
        let entity_insp_toggle = cx.entity().downgrade();
        let inspector_summary = match self.state.inspector.tab {
            InspectorTab::Changes => format!(
                "{} modified file(s) staged in Workbench",
                self.state.workbench.diff_viewer.files.len()
            ),
            InspectorTab::Memory => "Project memory & active skills indexed".to_owned(),
            InspectorTab::Plan => {
                let progress = self.state.session_plan.progress();
                format!(
                    "Session plan rev {} · {}/{} steps complete",
                    self.state.session_plan.state.revision, progress.completed, progress.total
                )
            }
        };
        let inspector = InspectorShell::new(self.state.inspector)
            .on_mode_change(move |mode, _w, app: &mut App| {
                let _ = entity_insp_mode.update(app, |view, cx| {
                    view.state.set_workspace_mode(mode);
                    cx.notify();
                });
            })
            .on_tab_change(move |tab, _w, app: &mut App| {
                let _ = entity_insp_tab.update(app, |view, cx| {
                    view.state.inspector.set_tab(tab);
                    cx.notify();
                });
            })
            .on_toggle(move |open, _w, app: &mut App| {
                let _ = entity_insp_toggle.update(app, |view, cx| {
                    let rm = view.state.reduce_motion;
                    view.state.inspector.set_open(open, rm);
                    cx.notify();
                });
            })
            .child(
                div()
                    .text_size(px(t.meta))
                    .text_color(to_gpui_hsla(c.ink_muted))
                    .child(inspector_summary),
            );

        let main_col = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .p(px(12.0))
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(collab_strip)
            .child(div().flex_1().min_h_0().w_full().child(canvas))
            .child(composer);

        div()
            .size_full()
            .flex()
            .flex_row()
            .min_w_0()
            .min_h_0()
            .child(main_col)
            .child(inspector)
            .into_any_element()
    }
}
