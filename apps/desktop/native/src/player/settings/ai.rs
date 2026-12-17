use super::*;
use openplayer_integration::{Harness, Status};

impl PlayerView {
    pub(super) fn ai_settings(&self, cx: &Context<Self>) -> Div {
        let ui = &self.ui;
        let palette = self.palette;
        let policy = &self.control.policy;
        let label = |key: &str| ui.label(&format!("settings.ai.{key}"));
        let line = || div().flex().items_center().gap_2();
        let toggle = |id: &str, title: SharedString, active: bool, args: Value| {
            line().child(div().flex_1().child(title)).child(command(
                text_button(
                    item_id("ai", id),
                    ui.label(if active {
                        "common.enabled"
                    } else {
                        "common.disabled"
                    }),
                    palette,
                    active,
                ),
                "aiControl",
                args,
                true,
                cx,
            ))
        };
        let mut panel = div()
            .flex()
            .flex_col()
            .gap_3()
            .child(heading(label("title"), palette))
            .child(
                card(palette)
                    .child(toggle(
                        "access",
                        label("access"),
                        policy.enabled,
                        json!(["enable"]),
                    ))
                    .child(div().text_color(palette.muted).child(label("notice")))
                    .when_some(self.control.message, |card, key| {
                        card.child(div().text_color(palette.accent).child(ui.label(key)))
                    }),
            );
        let mut clients = card(palette)
            .child(heading(label("clients"), palette))
            .child(div().text_color(palette.muted).child(label("clientHint")));
        for (i, client) in Harness::ALL.iter().enumerate() {
            let status = self.control.status[i];
            let action = match status {
                Status::Missing => "install",
                Status::Installed => "update",
                _ => "repair",
            };
            let button = |key: &str, op: &str| {
                command(
                    text_button(item_id(key, client.name()), label(key), palette, false),
                    "aiControl",
                    json!([op, i]),
                    !self.control.syncing,
                    cx,
                )
            };
            clients = clients.child(
                line()
                    .child(div().flex_1().child(client.name()))
                    .child(
                        div()
                            .text_color(palette.muted)
                            .child(label(&format!("{status:?}"))),
                    )
                    .when(status != Status::Conflict, |row| {
                        row.child(button(action, "install"))
                    })
                    .when(
                        !matches!(status, Status::Missing | Status::Conflict),
                        |row| row.child(button("remove", "remove")),
                    ),
            );
        }
        panel = panel.child(clients);
        let mut folders = card(palette).child(
            line()
                .child(div().flex_1().child(heading(label("folders"), palette)))
                .child(command(
                    text_button("ai-folder", label("add"), palette, false),
                    "aiControl",
                    json!(["pick"]),
                    true,
                    cx,
                )),
        );
        for root in &policy.roots {
            let path = root.to_string_lossy();
            folders = folders.child(
                line()
                    .child(div().flex_1().min_w_0().truncate().child(path.to_string()))
                    .child(command(
                        text_button(item_id("remove-ai", &path), label("remove"), palette, false),
                        "aiControl",
                        json!(["removeRoot", root]),
                        true,
                        cx,
                    )),
            );
        }
        for key in [
            "settings",
            "history",
            "subtitles",
            "frames",
            "audio",
            "export",
            "record",
        ] {
            folders = folders.child(toggle(
                key,
                label(key),
                policy.scopes.contains(key),
                json!(["scope", key]),
            ));
        }
        let available = self.control_plugins();
        let mut plugins = card(palette)
            .child(heading(label("plugins"), palette))
            .when(available.is_empty(), |card| {
                card.child(div().text_color(palette.muted).child(label("empty")))
            });
        for (id, key, title) in available {
            plugins = plugins.child(toggle(
                &id,
                title.into(),
                policy.plugins.get(&id) == Some(&key),
                json!(["plugin", id]),
            ));
        }
        for (name, choices) in self.provider_choices() {
            let mut buttons = line().flex_wrap().child(name.clone());
            for (id, title) in choices {
                buttons = buttons.child(command(
                    text_button(
                        item_id(&name, &id),
                        title,
                        palette,
                        policy.providers.get(&name) == Some(&id),
                    ),
                    "aiControl",
                    json!(["provider", name, id]),
                    true,
                    cx,
                ));
            }
            plugins = plugins.child(buttons);
        }
        panel.child(folders).child(plugins)
    }
}
