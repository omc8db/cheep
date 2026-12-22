use ammonia::Builder;
use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd, html};
use regex::{Regex, RegexBuilder};
use std::sync::OnceLock;
use syntect::{
    highlighting::ThemeSet,
    html::{ClassStyle, ClassedHTMLGenerator, css_for_theme_with_class_style},
    parsing::SyntaxSet,
};

use crate::{
    db::{Emoji, Invite, Message, SearchResult, Thread, ThreadNotificationPreference, User},
    reactions::EmojiCatalog,
};

pub fn escape_html(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#x27;")
}

fn picture_url(path: &str) -> String {
    if path.starts_with("http://") || path.starts_with("https://") {
        path.to_owned()
    } else {
        format!("/uploads/{path}")
    }
}

fn avatar_html(name: &str, picture: Option<&str>, class: &str) -> String {
    picture
        .map(|path| {
            format!(
                r#"<img class="{class}" src="{}" alt="">"#,
                escape_html(&picture_url(path))
            )
        })
        .unwrap_or_else(|| {
            format!(
                r#"<span class="{class} profile-fallback" aria-hidden="true">{}</span>"#,
                escape_html(&name.chars().next().unwrap_or('?').to_string())
            )
        })
}

fn shell(title: &str, body: String) -> String {
    let scripts = format!(
        include_str!("templates/shell-scripts.html"),
        htmx_version = format!("{:016x}", crate::HTMX_VERSION),
        sse_version = format!("{:016x}", crate::SSE_VERSION),
        composer_version = format!("{:016x}", crate::COMPOSER_VERSION),
        shell_version = format!("{:016x}", crate::SHELL_VERSION),
        reaction_version = format!("{:016x}", crate::REACTION_VERSION)
    );
    format!(
        include_str!("templates/shell.html"),
        escape_html(title),
        body = body,
        CSS_URL = format!("/style.css?v={:016x}", crate::CSS_VERSION),
        scripts = scripts
    )
}

fn header(user: &User) -> String {
    let picture = avatar_html(&user.name, user.picture.as_deref(), "header-avatar");
    let server_name = std::env::var("CHEEP_SERVER_NAME").unwrap_or_else(|_| "Cheep".into());
    format!(
        include_str!("templates/header.html"),
        quick = quick_search(),
        picture = picture,
        name = escape_html(&user.name),
        server_name = escape_html(&server_name),
        account_menu = account_menu()
    )
}

fn account_menu() -> String {
    r#"<nav aria-label="Account">
      <button class="theme-toggle-menu" type="button">Switch theme</button>
      <a href="/invite/new">Invite people</a><a href="/settings">Settings</a>
      <a href="/users">Users</a><a href="/reactions">Custom reactions</a>
      <a href="https://github.com/omc8db/cheep">About Cheep</a>
      <form action="/logout" method="post"><button>Log out</button></form>
    </nav>"#
        .to_owned()
}

pub fn render_landing() -> String {
    shell("Welcome", include_str!("templates/landing.html").into())
}

pub fn render_login(error: Option<&str>) -> String {
    let error = error
        .map(|v| format!(r#"<p class="error">{}</p>"#, escape_html(v)))
        .unwrap_or_default();
    shell(
        "Log in",
        format!(include_str!("templates/login.html"), error = error),
    )
}

pub fn render_register(invite: &Invite, server_name: &str, error: Option<&str>) -> String {
    let error = error
        .map(|v| format!(r#"<p class="error">{}</p>"#, escape_html(v)))
        .unwrap_or_default();
    shell(
        "Register",
        format!(
            include_str!("templates/register.html"),
            code = escape_html(&invite.code),
            inviter = escape_html(&invite.inviter_name),
            server_name = escape_html(server_name),
            error = error
        ),
    )
}

pub fn render_invalid_invite() -> String {
    shell(
        "Invalid invite",
        include_str!("templates/invalid-invite.html").into(),
    )
}

pub fn render_invite_page(user: &User) -> String {
    shell(
        "Invite people",
        format!(
            include_str!("templates/invite-new.html"),
            header = header(user)
        ),
    )
}

pub fn render_invite_created(user: &User, code: &str) -> String {
    shell(
        "Invite ready",
        format!(
            include_str!("templates/invite-created.html"),
            header = header(user),
            code = escape_html(code)
        ),
    )
}

pub fn render_thread_list(threads: &[Thread], current: i64) -> String {
    let mut active = String::new();
    let mut archived = threads
        .iter()
        .filter(|thread| thread.archived)
        .collect::<Vec<_>>();
    archived.sort_by_key(|thread| std::cmp::Reverse(thread.last_message_id));

    for thread in threads.iter().filter(|thread| !thread.archived) {
        let mut depth = 0;
        let mut parent = thread.parent_id;
        while let Some(id) = parent {
            depth += 1;
            parent = threads
                .iter()
                .find(|t| t.id == id)
                .and_then(|t| t.parent_id);
            if depth > threads.len() {
                break;
            }
        }
        let tagged = if thread.tagged {
            r#"<span class="tag-pip" title="Tagged"></span>"#
        } else {
            ""
        };
        let unread = if thread.unread && !thread.muted && thread.unread_count > 0 {
            format!(
                r#"<span class="unread-badge" aria-label="{} unread messages">{}</span>"#,
                thread.unread_count, thread.unread_count
            )
        } else {
            String::new()
        };
        let has_children = threads
            .iter()
            .any(|candidate| candidate.parent_id == Some(thread.id));
        let fold = if has_children {
            r#"<button class="thread-fold" type="button" data-folded="false" title="Fold subtree" aria-label="Fold subtree">▾</button>"#
        } else {
            r#"<span class="thread-fold-spacer" aria-hidden="true"></span>"#
        };
        active.push_str(&render_thread_row(
            thread, current, depth, &fold, &unread, tagged,
        ));
    }
    let archived_output = render_archived_fragment(
        &archived
            .iter()
            .take(5)
            .map(|thread| (*thread).clone())
            .collect::<Vec<_>>(),
        5,
        archived.len() > 5,
    );
    format!(
        include_str!("templates/thread-list.html"),
        active = active,
        archived_output = archived_output,
        current = current
    )
}

pub fn render_thread_row(
    thread: &Thread,
    current: i64,
    depth: usize,
    fold: &str,
    unread: &str,
    tagged: &str,
) -> String {
    let (next, title, icon, watching) = match thread.notification_preference {
        ThreadNotificationPreference::Muted => (
            "normal",
            "Notifications muted. Switch to mention-only notifications",
            r#"<path d="M18 8a6 6 0 0 0-12 0c0 7-3 7-3 9h14c1 0 2-1 2-2M13.7 21a2 2 0 0 1-3.4 0M4 4l16 16"></path>"#,
            "",
        ),
        ThreadNotificationPreference::Watching => (
            "muted",
            "Watching all posts. Mute notifications",
            r#"<path d="M2 12s3.5-7 10-7 10 7 10 7-3.5 7-10 7S2 12 2 12Z"></path><circle cx="12" cy="12" r="2.5"></circle>"#,
            r#"<svg class="thread-watching-icon" viewBox="0 0 24 24" aria-label="Watching all posts"><path d="M2 12s3.5-7 10-7 10 7 10 7-3.5 7-10 7S2 12 2 12Z"></path><circle cx="12" cy="12" r="2.5"></circle></svg>"#,
        ),
        ThreadNotificationPreference::Normal => (
            "watching",
            "Mention-only notifications. Watch all posts",
            r#"<path d="M18 8a6 6 0 0 0-12 0c0 7-3 7-3 9h18c0-2-3-2-3-9ZM13.7 21a2 2 0 0 1-3.4 0"></path>"#,
            "",
        ),
    };
    format!(
        include_str!("templates/thread-row.html"),
        if thread.id == current { "current" } else { "" },
        if thread.unread { "unread" } else { "" },
        if thread.muted { "muted" } else { "" },
        if thread.notification_preference == ThreadNotificationPreference::Watching {
            "watching"
        } else {
            ""
        },
        depth = depth,
        fold = fold,
        unread = unread,
        id = thread.id,
        name = escape_html(&thread.name),
        next_preference = next,
        current_thread = current,
        notification_title = title,
        notification_icon = icon,
        watching = watching,
        tagged = tagged
    )
}

pub fn render_single_thread_row(thread: &Thread, threads: &[Thread], current: i64) -> String {
    let mut depth = 0;
    let mut parent = thread.parent_id;
    while let Some(id) = parent {
        depth += 1;
        parent = threads
            .iter()
            .find(|candidate| candidate.id == id)
            .and_then(|candidate| candidate.parent_id);
        if depth > threads.len() {
            break;
        }
    }
    let fold = if threads
        .iter()
        .any(|candidate| candidate.parent_id == Some(thread.id))
    {
        r#"<button class="thread-fold" type="button" data-folded="false" title="Fold subtree" aria-label="Fold subtree">▾</button>"#
    } else {
        r#"<span class="thread-fold-spacer" aria-hidden="true"></span>"#
    };
    let unread = if thread.unread && !thread.muted && thread.unread_count > 0 {
        format!(
            r#"<span class="unread-badge" aria-label="{} unread messages">{}</span>"#,
            thread.unread_count, thread.unread_count
        )
    } else {
        String::new()
    };
    let tagged = if thread.tagged {
        r#"<span class="tag-pip" title="Tagged"></span>"#
    } else {
        ""
    };
    render_thread_row(thread, current, depth, fold, &unread, tagged)
}

pub fn render_archived_fragment(threads: &[Thread], next_offset: i64, has_more: bool) -> String {
    let mut output = String::new();
    for thread in threads {
        output.push_str(&format!(
            include_str!("templates/archived-thread.html"),
            "",
            id = thread.id,
            name = escape_html(&thread.name)
        ));
    }
    if has_more {
        output.push_str(&format!(
            include_str!("templates/archived-more.html"),
            next_offset = next_offset
        ));
    }
    output
}

struct MarkdownRenderer<'a> {
    emojis: &'a EmojiCatalog,
    tag: Option<(Regex, String)>,
    highlight: Option<Regex>,
}

impl<'a> MarkdownRenderer<'a> {
    fn new(
        emojis: &'a EmojiCatalog,
        tag_name: Option<&str>,
        highlight: Option<(&str, &str)>,
    ) -> Self {
        let tag = tag_name.and_then(|name| {
            RegexBuilder::new(&format!(r"(?i)@{}", regex::escape(name)))
                .build()
                .ok()
                .map(|regex| {
                    (
                        regex,
                        format!(
                            r#"<span class="tagged-mention">@{}</span>"#,
                            escape_html(name)
                        ),
                    )
                })
        });
        Self {
            emojis,
            tag,
            highlight: highlight.and_then(|(query, mode)| highlight_regex(query, mode)),
        }
    }
}

fn markdown_to_html(markdown: &str, renderer: &MarkdownRenderer<'_>) -> String {
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_SMART_PUNCTUATION;
    let parser = Parser::new_ext(markdown, options);
    let mut events = Vec::new();
    let mut reaction_placeholders = Vec::new();
    static REACTION_TOKEN: OnceLock<Regex> = OnceLock::new();
    let reaction_token = REACTION_TOKEN.get_or_init(|| {
        Regex::new(r":([A-Za-z0-9_+-]+):").expect("valid reaction shortcode regex")
    });
    let mut code_block = None::<(String, String)>;
    for event in parser {
        match event {
            Event::Start(Tag::CodeBlock(kind)) => {
                let language = match kind {
                    CodeBlockKind::Fenced(info) => info
                        .split_whitespace()
                        .next()
                        .unwrap_or_default()
                        .to_owned(),
                    CodeBlockKind::Indented => String::new(),
                };
                code_block = Some((language, String::new()));
            }
            Event::Text(text) if code_block.is_some() => {
                code_block.as_mut().unwrap().1.push_str(&text);
            }
            Event::End(TagEnd::CodeBlock) if code_block.is_some() => {
                let (language, code) = code_block.take().unwrap();
                let highlighted = highlight_code(&language, &code);
                events.push(Event::Html(highlighted.into()));
            }
            Event::Text(text) if code_block.is_none() => {
                let mut cursor = 0;
                for matched in reaction_token.find_iter(&text) {
                    let shortcode = &text[matched.start() + 1..matched.end() - 1];
                    let Some(emoji) = renderer.emojis.find(shortcode) else {
                        continue;
                    };
                    if matched.start() > cursor {
                        events.push(Event::Text(text[cursor..matched.start()].to_owned().into()));
                    }
                    let placeholder = format!("CHEEPREACTION{}TOKEN", emoji.id);
                    events.push(Event::Text(placeholder.clone().into()));
                    reaction_placeholders.push((placeholder, embedded_reaction_html(emoji)));
                    cursor = matched.end();
                }
                if cursor < text.len() {
                    events.push(Event::Text(text[cursor..].to_owned().into()));
                }
            }
            event if code_block.is_none() => events.push(event),
            _ => {}
        }
    }
    let mut rendered = String::new();
    html::push_html(&mut rendered, events.into_iter());
    let mut sanitizer = Builder::default();
    sanitizer
        .add_tag_attributes("pre", &["class"])
        .add_tag_attributes("code", &["class"])
        .add_tag_attributes("span", &["class"]);
    let mut rendered = sanitizer.clean(&rendered).to_string();
    for (placeholder, html) in reaction_placeholders {
        rendered = rendered.replace(&placeholder, &html);
    }
    if let Some((regex, replacement)) = &renderer.tag {
        rendered = regex
            .replace_all(&rendered, replacement.as_str())
            .to_string();
    }

    fn embedded_reaction_html(emoji: &Emoji) -> String {
        let icon = emoji
            .unicode
            .as_deref()
            .map(escape_html)
            .or_else(|| {
                emoji.filename.as_deref().map(|filename| {
                    format!(
                        r#"<img class="custom-emoji" src="/uploads/reactions/{}" alt=":{}:">"#,
                        escape_html(filename),
                        escape_html(&emoji.name)
                    )
                })
            })
            .unwrap_or_default();
        format!(
            r#"<span class="embedded-reaction" tabindex="0" aria-label="Reaction :{name}:"><span class="embedded-reaction-icon">{icon}</span><span class="embedded-reaction-preview" popover="manual"><span class="embedded-reaction-preview-icon">{icon}</span><strong>:{name}:</strong></span></span>"#,
            name = escape_html(&emoji.name)
        )
    }

    renderer
        .highlight
        .as_ref()
        .map(|regex| highlight_html(&rendered, regex))
        .unwrap_or(rendered)
}

fn syntax_data() -> &'static (SyntaxSet, syntect::highlighting::Theme) {
    static DATA: OnceLock<(SyntaxSet, syntect::highlighting::Theme)> = OnceLock::new();
    DATA.get_or_init(|| {
        let themes = ThemeSet::load_defaults();
        (
            SyntaxSet::load_defaults_newlines(),
            themes.themes["InspiredGitHub"].clone(),
        )
    })
}

fn highlight_code(language: &str, code: &str) -> String {
    let (syntax_set, _) = syntax_data();
    let syntax = syntax_set
        .find_syntax_by_token(language)
        .unwrap_or_else(|| syntax_set.find_syntax_plain_text());
    let mut generator =
        ClassedHTMLGenerator::new_with_class_style(syntax, syntax_set, ClassStyle::Spaced);
    for line in code.lines().map(|line| format!("{line}\n")) {
        let _ = generator.parse_html_for_line_which_includes_newline(&line);
    }
    format!(
        r#"<pre class="code-highlight"><code class="language-{}">{}</code></pre>"#,
        escape_html(language),
        generator.finalize()
    )
}

pub fn syntect_css() -> String {
    let (_, theme) = syntax_data();
    css_for_theme_with_class_style(theme, ClassStyle::Spaced).unwrap_or_default()
}

fn highlight_regex(query: &str, _mode: &str) -> Option<Regex> {
    if query.is_empty() {
        return None;
    }
    RegexBuilder::new(query).case_insensitive(true).build().ok()
}

fn highlight_html(html: &str, regex: &Regex) -> String {
    let mut output = String::with_capacity(html.len());
    let mut cursor = 0;
    for matched in regex.find_iter(html) {
        let before = &html[cursor..matched.start()];
        let in_tag = before
            .rfind('<')
            .is_some_and(|open| before.rfind('>').is_none_or(|close| open > close));
        if in_tag {
            continue;
        }
        output.push_str(before);
        output.push_str("<mark>");
        output.push_str(matched.as_str());
        output.push_str("</mark>");
        cursor = matched.end();
    }
    output.push_str(&html[cursor..]);
    output
}

fn reaction_html(message: &Message) -> String {
    message
        .reactions
        .iter()
        .map(|reaction| {
            let icon = reaction
                .unicode
                .as_deref()
                .map(escape_html)
                .or_else(|| {
                    reaction
                        .filename
                        .as_deref()
                        .map(|f| format!(r#"<img src="/uploads/reactions/{f}" alt="">"#))
                })
                .unwrap_or_default();
            let reactors = reaction.reactors.iter().map(|reactor| {
                let picture = avatar_html(&reactor.name, reactor.picture.as_deref(), "reactor-avatar");
                format!(
                    r#"<span class="reactor" data-user-id="{}">{picture}<span>{}</span></span>"#,
                    reactor.id, escape_html(&reactor.name)
                )
            }).collect::<String>();
            let mine = if reaction.mine { " mine" } else { "" };
            format!(
                r#"<span class="reaction{mine}" tabindex="0" data-emoji-id="{emoji_id}" data-message-id="{message_id}">{icon} {count}<span class="reactor-popup" popover="manual"><span class="reactor-reaction"><span class="reactor-reaction-icon">{icon}</span><strong>:{name}:</strong></span>{reactors}</span></span>"#,
                emoji_id = reaction.emoji_id,
                message_id = message.id,
                name = escape_html(&reaction.name),
                count = reaction.count
            )
        })
        .collect()
}

fn reaction_picker(message: &Message) -> String {
    format!(
        include_str!("templates/reaction-picker.html"),
        id = message.id
    )
}

pub fn message_html(
    message: &Message,
    user: &User,
    custom_emojis: &EmojiCatalog,
    target: bool,
) -> String {
    let renderer = MarkdownRenderer::new(custom_emojis, Some(&user.username), None);
    message_html_inner(message, user, &renderer, target, false)
}

pub fn live_message_html(message: &Message, user: &User, custom_emojis: &EmojiCatalog) -> String {
    let renderer = MarkdownRenderer::new(custom_emojis, Some(&user.username), None);
    message_html_inner(message, user, &renderer, false, true)
}

fn message_html_inner(
    message: &Message,
    user: &User,
    renderer: &MarkdownRenderer<'_>,
    target: bool,
    new_message: bool,
) -> String {
    let picture = avatar_html(
        &message.author_name,
        message.author_picture.as_deref(),
        "message-avatar-image",
    );
    let edit = if message.author_id == Some(user.id) {
        format!(
            r##"<a href="/messages/{id}/edit" title="Edit" hx-get="/messages/{id}/edit"
        hx-target="#message-{id}" hx-swap="outerHTML" aria-label="Edit message">Edit</a>"##,
            id = message.id
        )
    } else {
        String::new()
    };
    let delete = if message.author_id == Some(user.id) || user.role == "admin" {
        format!(
            r#"<form action="/messages/{}/delete" method="post"><button title="Delete message" aria-label="Delete message">×</button></form>"#,
            message.id
        )
    } else {
        String::new()
    };
    let attachments = message_attachments(message);
    format!(
        include_str!("templates/message.html"),
        target_class = if target { "target" } else { "" },
        id = message.id,
        author_id = message.author_id.unwrap_or(0),
        new_class = if new_message { "message-new" } else { "" },
        edit = edit,
        delete = delete,
        copy = format_args!(
            r#"<button class="copy-link" type="button" title="Copy message link" aria-label="Copy message link" data-message-id="{id}">#</button>"#,
            id = message.id
        ),
        react = reaction_picker(message),
        picture = picture,
        author = format_args!(
            r#"<button class="username" type="button" data-name="{name}">{name}</button>"#,
            name = escape_html(&message.author_name)
        ),
        created_datetime = escape_html(&format!("{}Z", message.created_at.replace(' ', "T"))),
        created = escape_html(&message.created_at),
        body = markdown_to_html(&message.content, renderer),
        attachments = attachments,
        reactions = reaction_html(message)
    )
}

fn message_attachments(message: &Message) -> String {
    message
        .attachments
        .iter()
        .map(|a| {
            let full = format!("/uploads/{}/{}", message.id, a.filename);
            let escaped = escape_html(&full);
            if a.content_type.starts_with("image/") {
                let preview = a
                    .preview_filename
                    .as_deref()
                    .map(|p| format!("/uploads/{}/{}", message.id, p))
                    .unwrap_or(full);
                format!(
                    r#"<a class="attachment" href="{escaped}"><img src="{}" alt="{}"></a>"#,
                    escape_html(&preview),
                    escape_html(&a.original_name)
                )
            } else if a.content_type.starts_with("video/") {
                format!(r#"<video class="attachment" controls src="{escaped}"></video>"#)
            } else {
                format!(
                    r#"<a class="attachment" href="{escaped}">{}</a>"#,
                    escape_html(&a.original_name)
                )
            }
        })
        .collect()
}

fn older_sentinel(thread_id: i64, before: Option<i64>) -> String {
    before.map(|id| format!(
        r#"<div id="older-messages" class="history-sentinel older-history-sentinel" hx-get="/threads/{thread_id}/messages?before={id}" hx-trigger="intersect once" hx-swap="outerHTML"></div>"#
    )).unwrap_or_default()
}

fn newer_sentinel(thread_id: i64, after: Option<i64>) -> String {
    after.map(|id| format!(
        r#"<div id="newer-messages" class="history-sentinel" data-has-newer="true" hx-get="/threads/{thread_id}/messages?after={id}" hx-trigger="intersect once" hx-swap="outerHTML"></div>"#
    )).unwrap_or_default()
}

fn quick_search() -> String {
    include_str!("templates/quick-search.html").into()
}

pub fn render_chat(
    user: &User,
    thread: &Thread,
    threads: &[Thread],
    messages: &[Message],
    target: Option<i64>,
    custom_emojis: &EmojiCatalog,
    users: &[User],
    last_read: i64,
) -> String {
    let layout = render_chat_layout(
        user,
        thread,
        threads,
        messages,
        target,
        custom_emojis,
        users,
        last_read,
    );
    shell(
        &thread.name,
        format!(
            include_str!("templates/chat.html"),
            header = header(user),
            layout = layout
        ),
    )
}

pub fn render_chat_layout(
    user: &User,
    thread: &Thread,
    threads: &[Thread],
    messages: &[Message],
    target: Option<i64>,
    custom_emojis: &EmojiCatalog,
    users: &[User],
    last_read: i64,
) -> String {
    let user_catalog = serde_json::to_string(
        &users
            .iter()
            .filter(|candidate| candidate.id != 1)
            .map(|candidate| {
                serde_json::json!({
                    "name": candidate.name,
                    "username": candidate.username,
                    "picture": candidate.picture.as_deref().map(picture_url)
                })
            })
            .collect::<Vec<_>>(),
    )
    .unwrap_or_else(|_| "[]".into());
    let renderer = MarkdownRenderer::new(custom_emojis, Some(&user.username), None);
    let message_html = messages
        .iter()
        .map(|message| {
            let rendered = message_html_inner(
                message,
                user,
                &renderer,
                target == Some(message.id),
                false,
            );
            if last_read > 0
                && last_read == message.id
                && last_read < thread.last_message_id
            {
                format!(
                    r#"{rendered}<div class="last-read-rule" role="separator"><span>Last read</span></div>"#
                )
            } else {
                rendered
            }
        })
        .collect::<String>();
    let oldest = messages.first().map(|m| m.id);
    format!(
        include_str!("templates/chat-layout.html"),
        thread_list = render_thread_list(threads, thread.id),
        name = escape_html(&thread.name),
        id = thread.id,
        username = escape_html(&user.username),
        active_threads = threads
            .iter()
            .filter(|thread| !thread.archived && !thread.muted)
            .map(|thread| thread.id.to_string())
            .collect::<Vec<_>>()
            .join(","),
        user_id = user.id,
        user_admin = user.role == "admin",
        target_id = target.map(|id| id.to_string()).unwrap_or_default(),
        at_latest = if target.is_none() { "true" } else { "false" },
        messages = message_html,
        older = older_sentinel(thread.id, oldest),
        newer = newer_sentinel(thread.id, target.and(messages.last().map(|m| m.id))),
        user_catalog = user_catalog,
        profile_picture = avatar_html(&user.name, user.picture.as_deref(), "header-avatar"),
        user_name = escape_html(&user.name),
        account_menu = account_menu(),
    )
}

pub fn render_newer(
    thread_id: i64,
    messages: &[Message],
    user: &User,
    custom_emojis: &EmojiCatalog,
) -> String {
    let renderer = MarkdownRenderer::new(custom_emojis, Some(&user.username), None);
    let html = messages
        .iter()
        .map(|m| message_html_inner(m, user, &renderer, false, false))
        .collect::<String>();
    format!(
        "{html}{}",
        newer_sentinel(thread_id, messages.last().map(|m| m.id))
    )
}

pub fn render_older(
    thread_id: i64,
    messages: &[Message],
    user: &User,
    custom_emojis: &EmojiCatalog,
) -> String {
    let renderer = MarkdownRenderer::new(custom_emojis, Some(&user.username), None);
    let html = messages
        .iter()
        .map(|m| message_html_inner(m, user, &renderer, false, false))
        .collect::<String>();
    format!(
        "{}{html}",
        older_sentinel(thread_id, messages.first().map(|m| m.id))
    )
}

pub fn render_settings(user: &User, error: Option<&str>) -> String {
    let error = error
        .map(|v| format!(r#"<p class="error">{}</p>"#, escape_html(v)))
        .unwrap_or_default();
    let picture = user
        .picture
        .as_deref()
        .map(|path| {
            format!(
                r#"<img class="settings-avatar" src="{}" alt="Profile picture">"#,
                escape_html(&picture_url(path))
            )
        })
        .unwrap_or_else(|| avatar_html(&user.name, None, "settings-avatar"));
    shell(
        "Settings",
        format!(
            include_str!("templates/settings.html"),
            header = header(user),
            error = error,
            picture = picture,
            name = escape_html(&user.name),
            username = escape_html(&user.username)
        ),
    )
}

pub fn render_users(user: &User, users: &[User]) -> String {
    let rows = users
        .iter()
        .map(|u| {
            let avatar = avatar_html(&u.name, u.picture.as_deref(), "avatar");
            let actions = if user.role == "admin" && u.id != user.id {
                let (role, label, icon) = match u.role.as_str() {
                    "admin" => ("standard", "Make non-admin", "↓"),
                    _ => ("admin", "Make admin", "↑"),
                };
                format!(
                    include_str!("templates/user-actions.html"),
                    id = u.id,
                    role = role,
                    label = label,
                    icon = icon
                )
            } else {
                String::new()
            };
            format!(
                r#"<tr><td>{avatar}</td><td>{}<span class="username-secondary">@{}</span></td><td>{}</td><td>{}</td><td>{actions}</td></tr>"#,
                escape_html(&u.name),
                escape_html(&u.username),
                escape_html(&u.email),
                escape_html(&u.role)
            )
        })
        .collect::<String>();
    shell(
        "Users",
        format!(
            include_str!("templates/users.html"),
            header = header(user),
            rows = rows
        ),
    )
}

pub fn render_reactions(user: &User, emojis: &[Emoji], leaderboard: &[(Emoji, i64)]) -> String {
    let custom_grid = emojis
        .iter()
        .map(|e| {
            let filename = e.filename.as_deref().unwrap_or_default();
            format!(
                include_str!("templates/custom-emoji.html"),
                id = e.id,
                filename = escape_html(filename),
                name = escape_html(&e.name)
            )
        })
        .collect::<String>();
    let max_count = leaderboard.first().map(|(_, count)| *count).unwrap_or(1);
    let board = leaderboard
        .iter()
        .enumerate()
        .map(|(index, (e, count))| {
            let icon = e
                .unicode
                .as_deref()
                .map(escape_html)
                .or_else(|| {
                    e.filename
                        .as_deref()
                        .map(|f| format!(r#"<img src="/uploads/reactions/{f}" alt="">"#))
                })
                .unwrap_or_default();
            let width = count * 100 / max_count.max(1);
            format!(
                r#"<article><span>{rank}</span>{icon}<strong>{name}</strong><div class="bar"><span style="width:{width}%"></span></div><span>{count}</span></article>"#,
                rank = index + 1,
                name = escape_html(&e.name),
                width = width,
                count = count
            )
        })
        .collect::<String>();
    shell(
        "Reactions",
        format!(
            include_str!("templates/reactions.html"),
            header = header(user),
            custom_grid = custom_grid,
            board = board
        ),
    )
}

pub fn render_edit(user: &User, thread_id: i64, message: &Message) -> String {
    shell(
        "Edit message",
        format!(
            include_str!("templates/edit.html"),
            header = header(user),
            id = message.id,
            thread_id = thread_id,
            content = escape_html(&message.content)
        ),
    )
}

pub fn render_edit_fragment(user: &User, message: &Message) -> String {
    format!(
        include_str!("templates/edit-fragment.html"),
        id = message.id,
        author = escape_html(&user.name),
        content = escape_html(&message.content)
    )
}

pub fn render_search_results(
    results: &[SearchResult],
    query: &str,
    user: &User,
    custom_emojis: &EmojiCatalog,
) -> String {
    let renderer =
        MarkdownRenderer::new(custom_emojis, Some(&user.username), Some((query, "regex")));
    results
        .iter()
        .map(|result| {
            let message = &result.message;
            format!(
                r#"<section class="search-result"><span class="search-result-thread">{thread}</span><article class="message"><div class="message-avatar">{picture}</div><div class="message-main"><div class="author"><strong>{author}</strong><time>{time}</time></div><div class="body">{body}</div><div inert>{attachments}<div class="reactions">{reactions}</div></div></div></article><a class="search-result-link" href="/threads/{thread_id}?message={id}" aria-label="Open message in {thread}"></a></section>"#,
                thread_id = result.thread_id,
                id = result.id,
                thread = escape_html(&result.thread_name),
                picture = avatar_html(&message.author_name, message.author_picture.as_deref(), "message-avatar-image"),
                author = escape_html(&message.author_name),
                time = escape_html(&message.created_at),
                body = markdown_to_html(&message.content, &renderer),
                attachments = message_attachments(message),
                reactions = reaction_html(message)
            )
        })
        .collect()
}

pub fn render_search(context: &SearchRenderContext<'_>, results: &[SearchResult]) -> String {
    let SearchRenderContext {
        user,
        q,
        from,
        to,
        preset,
        custom_emojis,
        users,
        threads,
        selected_users,
        selected_threads,
        sort,
        dir,
    } = context;
    let q = *q;
    let sort = *sort;
    let dir = *dir;
    let from = *from;
    let to = *to;
    shell(
        "Search",
        format!(
            include_str!("templates/search.html"),
            header = header(user),
            q = escape_html(q),
            from = escape_html(from),
            to = escape_html(to),
            custom_hidden = if *preset == "custom" { "" } else { "hidden" },
            custom_disabled = if *preset == "custom" { "" } else { "disabled" },
            preset_options = [
                ("today", "Last 24 hours"),
                ("week", "Last week"),
                ("month", "Last month"),
                ("year", "Last year"),
                ("all", "All time"),
                ("custom", "Custom"),
                ("30days", "Last 30 days"),
            ].iter().map(|(value, label)| format!(
                r#"<option value="{value}"{}>{label}</option>"#,
                if *preset == *value { " selected" } else { "" }
            )).collect::<String>(),
            user_options = users
                .iter()
                .filter(|user| user.id != 1)
                .map(|user| format!(
                    r#"<label><input type="checkbox" data-filter="user" value="{}"{}><span>{} <small>@{}</small></span></label>"#,
                    user.id,
                    if selected_users.is_none_or(|ids| ids.contains(&user.id)) { " checked" } else { "" },
                    escape_html(&user.name),
                    escape_html(&user.username)
                ))
                .collect::<String>(),
            thread_options = threads
                .iter()
                .map(|thread| format!(
                    r#"<label><input type="checkbox" data-filter="thread" value="{}"{}><span>{}</span></label>"#,
                    thread.id,
                    if selected_threads.is_none_or(|ids| ids.contains(&thread.id)) { " checked" } else { "" },
                    escape_html(&thread.name)
                ))
                .collect::<String>(),
            selected_users = selected_users.map(|ids| ids.iter().map(i64::to_string).collect::<Vec<_>>().join(",")).unwrap_or_else(|| "*".into()),
            selected_threads = selected_threads.map(|ids| ids.iter().map(i64::to_string).collect::<Vec<_>>().join(",")).unwrap_or_else(|| "*".into()),
            sort = escape_html(sort),
            dir = escape_html(dir),
            thread_sort = if sort == "thread" {
                if dir == "asc" { "▲" } else { "▼" }
            } else { "" },
            date_sort = if sort == "date" {
                if dir == "asc" { "▲" } else { "▼" }
            } else { "" },
            author_sort = if sort == "author" {
                if dir == "asc" { "▲" } else { "▼" }
            } else { "" },
            rows = render_search_rows(results, q, user, custom_emojis, 50, results.len() == 50)
        ),
    )
}

pub struct SearchRenderContext<'a> {
    pub user: &'a User,
    pub q: &'a str,
    pub from: &'a str,
    pub to: &'a str,
    pub preset: &'a str,
    pub custom_emojis: &'a EmojiCatalog,
    pub users: &'a [User],
    pub threads: &'a [Thread],
    pub selected_users: Option<&'a [i64]>,
    pub selected_threads: Option<&'a [i64]>,
    pub sort: &'a str,
    pub dir: &'a str,
}

pub fn render_search_rows(
    results: &[SearchResult],
    query: &str,
    user: &User,
    custom_emojis: &EmojiCatalog,
    next_offset: i64,
    has_more: bool,
) -> String {
    let renderer =
        MarkdownRenderer::new(custom_emojis, Some(&user.username), Some((query, "regex")));
    let mut output = results
        .iter()
        .map(|result| {
            let content = markdown_to_html(&result.message.content, &renderer);
            format!(
                r#"<tr><td><a href="/threads/{thread_id}?message={id}">{thread}</a></td><td>{date}</td><td>{author}</td><td class="body search-message-cell">{content}<a class="search-result-link" href="/threads/{thread_id}?message={id}" aria-label="Open message in {thread}"></a></td></tr>"#,
                thread_id = result.thread_id,
                id = result.id,
                thread = escape_html(&result.thread_name),
                date = escape_html(&result.message.created_at),
                content = content,
                author = escape_html(&result.message.author_name),
            )
        })
        .collect::<String>();
    if has_more {
        output.push_str(&format!(
            r##"<tr id="search-more"><td colspan="4"><div class="search-more" hx-get="/search/results" hx-include="#search-controls" hx-vals='{{"offset":{next_offset}}}' hx-trigger="intersect once" hx-target="#search-more" hx-swap="outerHTML" hx-sync="#search-controls:replace">Loading…</div></td></tr>"##
        ));
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thread_actions_render_accessible_icons_for_both_mute_states() {
        let mut thread = Thread {
            id: 1,
            name: "Birds".into(),
            parent_id: None,
            unread: false,
            unread_count: 0,
            muted: false,
            notification_preference: ThreadNotificationPreference::Normal,
            tagged: false,
            archived: false,
            last_message_id: 0,
        };
        let unmuted = render_thread_list(&[thread.clone()], 1);
        assert!(unmuted.contains(r#"aria-label="Mention-only notifications. Watch all posts""#));
        assert!(unmuted.contains(r#"name="preference" value="watching""#));
        assert!(unmuted.contains(r#"aria-label="Archive thread""#));
        assert!(unmuted.contains(r#"aria-label="Rename thread""#));
        assert!(unmuted.contains(r#"aria-label="Create child thread""#));
        assert!(unmuted.contains(r#"name="current_thread" value="1""#));
        assert!(unmuted.contains(r#"class="thread-row current"#));

        let background = render_thread_list(&[thread.clone()], 2);
        assert!(!background.contains(r#"class="thread-row current"#));
        assert!(background.contains(r#"name="current_thread" value="2""#));

        thread.muted = true;
        thread.notification_preference = ThreadNotificationPreference::Muted;
        let muted = render_thread_list(&[thread.clone()], 1);
        assert!(
            muted.contains(
                r#"aria-label="Notifications muted. Switch to mention-only notifications""#
            )
        );
        assert!(muted.contains(r#"name="preference" value="normal""#));
        assert!(!muted.contains("line-through"));

        thread.muted = false;
        thread.notification_preference = ThreadNotificationPreference::Watching;
        let watching = render_thread_list(&[thread.clone()], 1);
        assert!(watching.contains(r#"class="thread-watching-icon""#));
        assert!(watching.contains(r#"name="preference" value="muted""#));

        thread.archived = true;
        let archived = render_thread_list(&[thread], 1);
        assert!(archived.contains(r#"aria-label="Unarchive thread""#));
    }

    #[test]
    fn fenced_code_blocks_are_highlighted() {
        let emojis = EmojiCatalog::new(vec![]).unwrap();
        let renderer = MarkdownRenderer::new(&emojis, None, None);
        let rendered = markdown_to_html("```rust\nfn main() {}\n```", &renderer);
        assert!(rendered.contains("code-highlight"));
        assert!(rendered.contains("language-rust"));
        assert!(rendered.contains("class=\"source rust\""));
    }

    #[test]
    fn reaction_shortcodes_render_previews_but_not_inside_code() {
        let emojis = EmojiCatalog::new(vec![
            Emoji {
                id: 1,
                name: "party".into(),
                unicode: Some("🎉".into()),
                filename: None,
            },
            Emoji {
                id: 2,
                name: "dance".into(),
                unicode: None,
                filename: Some("dance.gif".into()),
            },
        ])
        .unwrap();
        let renderer = MarkdownRenderer::new(&emojis, None, None);
        let rendered = markdown_to_html(":party: :dance:\n\n`:party:`", &renderer);
        assert!(rendered.contains("class=\"embedded-reaction\""));
        assert!(rendered.contains("class=\"embedded-reaction-preview\""));
        assert!(rendered.contains("/uploads/reactions/dance.gif"));
        assert!(rendered.contains("<code>:party:</code>"));
    }

    #[test]
    fn shared_renderer_preserves_mentions_reactions_and_search_highlights() {
        let emojis = EmojiCatalog::new(vec![Emoji {
            id: 1,
            name: "party".into(),
            unicode: Some("🎉".into()),
            filename: None,
        }])
        .unwrap();
        let renderer = MarkdownRenderer::new(&emojis, Some("wren"), Some(("bird", "regex")));
        for content in ["@wren :party: bird", "bird @wren :party:"] {
            let rendered = markdown_to_html(content, &renderer);
            assert!(rendered.contains(r#"<span class="tagged-mention">@wren</span>"#));
            assert!(rendered.contains(r#"aria-label="Reaction :party:""#));
            assert!(rendered.contains("<mark>bird</mark>"));
        }
    }

    #[test]
    fn edit_fragment_listens_for_saved_message() {
        let user = User {
            id: 2,
            name: "Wren".into(),
            username: "wren".into(),
            email: String::new(),
            password_hash: String::new(),
            picture: None,
            role: "standard".into(),
        };
        let message = Message {
            id: 42,
            author_id: Some(user.id),
            author_name: user.name.clone(),
            author_picture: None,
            created_at: String::new(),
            content: "Hello".into(),
            attachments: vec![],
            reactions: vec![],
        };
        let fragment = render_edit_fragment(&user, &message);
        assert!(fragment.contains(r#"sse-swap="replace-message-42""#));
        assert!(fragment.contains(r#"hx-swap="outerHTML""#));
    }

    #[test]
    fn search_results_link_the_message_without_duplicating_dates() {
        let user = User {
            id: 2,
            name: "Wren".into(),
            username: "wren".into(),
            email: String::new(),
            password_hash: String::new(),
            picture: None,
            role: "standard".into(),
        };
        let result = SearchResult {
            id: 42,
            thread_id: 7,
            thread_name: "Birds".into(),
            message: Message {
                id: 42,
                author_id: Some(2),
                author_name: "Wren".into(),
                author_picture: None,
                created_at: "2024-03-31 12:30:00".into(),
                content: "Hello birds".into(),
                attachments: vec![],
                reactions: vec![],
            },
        };
        let emojis = EmojiCatalog::new(vec![]).unwrap();
        let quick = render_search_results(&[result.clone()], "birds", &user, &emojis);
        assert_eq!(quick.matches("2024-03-31 12:30:00").count(), 1);
        assert!(quick.contains(r#"class="search-result-link" href="/threads/7?message=42""#));
        assert!(!quick.contains("message-actions"));
        let rows = render_search_rows(&[result], "birds", &user, &emojis, 50, false);
        assert!(rows.contains(r#"<td>Wren</td><td class="body search-message-cell">"#));
        assert!(rows.contains(r#"class="search-result-link" href="/threads/7?message=42""#));
        assert!(!rows.contains("search-result-open"));
    }
}
