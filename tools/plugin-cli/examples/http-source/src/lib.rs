//! Example server uses GET /collection, /media/{id}, /play/{id}, /poster/{id}.
//! The installation contains no login details or preset server.
use openplayer_plugin_sdk::*;
fn plan(source: &str, request: SourceRequest) -> Option<SourcePlan> {
    if source != "shows" {
        return None;
    }
    let mut plan = SourcePlan::default();
    plan.path = match request {
        SourceRequest::List {
            parent,
            offset,
            limit,
        } => {
            plan.query.insert("folder".into(), parent);
            range(&mut plan, offset, limit);
            "collection".into()
        }
        SourceRequest::Search {
            text,
            offset,
            limit,
        } => {
            plan.query.insert("q".into(), text);
            range(&mut plan, offset, limit);
            "collection".into()
        }
        SourceRequest::Metadata { id } => format!("media/{id}"),
        SourceRequest::Poster { id } => format!("poster/{id}"),
        SourceRequest::Resolve { id } => format!("play/{id}"),
    };
    plan.fields.insert("items".into(), "/videos".into());
    plan.fields.insert("total".into(), "/count".into());
    plan.fields.insert("name".into(), "/title".into());
    Some(plan)
}
fn range(plan: &mut SourcePlan, offset: u32, limit: u32) {
    plan.query.insert("start".into(), offset.to_string());
    plan.query.insert("size".into(), limit.to_string());
}
fn invoke(index: u32, _: PlaybackContext) -> Option<u32> {
    (index == 0).then_some(0)
}
fn render(request: ViewRequest) -> ViewResponse {
    let t = |cn, en| if request.chinese { cn } else { en };
    let mut out = ViewResponse::default();
    let mut query = serde_json::from_str::<CatalogQuery>(&request.state).unwrap_or_default();
    query.section = Section::Remote;
    query.limit = 20;
    match request.event {
        ViewEvent::Completed { text } => {
            if let Ok(page) = serde_json::from_str::<CatalogPage>(&text) {
                if let Some(source) = page.options.get("remoteSource") {
                    query.source.clone_from(source);
                }
                out.input("term", t("查找影片", "Find videos"), query.text.clone());
                out.button("search", t("搜索", "Search"), true);
                out.button("root", t("根目录", "Root"), false);
                for item in page.items {
                    if !item.unavailable {
                        let prefix = if item.folder { "folder" } else { "play" };
                        out.button(&format!("{prefix}.{}", item.id), item.title, false);
                    }
                }
                if query.offset > 0 {
                    out.button("prev", t("上一页", "Previous"), false);
                }
                if page.total > query.offset + query.limit as u32 {
                    out.button("next", t("下一页", "Next"), false);
                }
                out.button("reset", t("切换连接", "Change connection"), false);
                out.state = serde_json::to_string(&query).unwrap();
                return out;
            }
        }
        ViewEvent::Click { id } if id != "reset" => {
            let mut action = CatalogAction::Read;
            match id.as_str() {
                "connect" => {
                    let address = request.fields.get("address").cloned().unwrap_or_default();
                    action = CatalogAction::Connect {
                        protocol: "shows".into(),
                        endpoint: address,
                        username: String::new(),
                        label: String::new(),
                    };
                }
                "next" => query.offset = query.offset.saturating_add(20),
                "prev" => query.offset = query.offset.saturating_sub(20),
                "root" | "search" => {
                    query.group.clear();
                    query.offset = 0;
                    query.text = if id == "search" {
                        request.fields.get("term").cloned().unwrap_or_default()
                    } else {
                        String::new()
                    };
                }
                _ if id.starts_with("folder.") => {
                    query.group = id[7..].to_owned();
                    query.offset = 0;
                    query.text.clear();
                }
                _ if id.starts_with("play.") => {
                    action = CatalogAction::Play {
                        id: id[5..].to_owned(),
                        restart: false,
                    }
                }
                _ => return out,
            }
            out.state = serde_json::to_string(&query).unwrap();
            out.command = Some(ViewCommand::Catalog {
                request: Box::new(CatalogRequest { action, query }),
            });
            return out;
        }
        ViewEvent::Failed => out.label(t("无法连接，请检查服务器。", "Check the server address.")),
        _ => {}
    }
    out.input("address", t("服务器地址", "Server URL"), "");
    out.button("connect", t("连接", "Connect"), true);
    out
}
export_plugin!(invoke);
export_view!(render);
export_source!(plan);

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn maps_custom_list_and_stream() {
        let list = plan(
            "shows",
            SourceRequest::List {
                parent: "abc".into(),
                offset: 40,
                limit: 20,
            },
        )
        .unwrap();
        list.validate().unwrap();
        assert_eq!(list.query["start"], "40");
        assert_eq!(list.fields["name"], "/title");
        assert_eq!(
            plan("shows", SourceRequest::Resolve { id: "m42".into() })
                .unwrap()
                .path,
            "play/m42"
        );
        assert!(plan("other", SourceRequest::Poster { id: "1".into() }).is_none());
    }
}
