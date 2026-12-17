use ammonia::Builder;
use pulldown_cmark::{Options, Parser, html};

use crate::db::{Message, SearchResult, Thread, User};

const CSS: &str = r#"
:root { color-scheme: light dark; font-family: sans-serif; }
* { box-sizing: border-box; }
body { margin: 0; background: #f4f4f4; color: #222; }
a { color: #075c88; }
main { max-width: 72rem; margin: 0 auto; padding: 1rem; }
header { display: flex; align-items: center; gap: .75rem; margin-bottom: 1rem; }
header h1 { margin: 0; }
header nav { margin-left: auto; display: flex; gap: .75rem; }
header img, .author img { width: 2rem; height: 2rem; border-radius: 50%; object-fit: cover; }
.layout { display: grid; grid-template-columns: 11rem minmax(0, 1fr); gap: 1rem; }
.sidebar, .chat, .panel { background: #fff; padding: 1rem; border-radius: .4rem; }
.sidebar a { display: block; padding: .35rem 0; text-decoration: none; }
.sidebar a.current { font-weight: bold; }
form { display: grid; gap: .65rem; }
input, textarea, select, button { font: inherit; padding: .65rem; }
textarea { min-height: 7rem; resize: vertical; }
button { cursor: pointer; }
.auth { max-width: 28rem; margin: 3rem auto; }
.auth-grid { display: grid; grid-template-columns: 1fr 1fr; gap: 1rem; }
.message { padding: .75rem 0; border-bottom: 1px solid #ddd; }
.author { display: flex; align-items: center; gap: .45rem; font-size: .85rem; }
.author time { color: #777; }
.body { overflow-wrap: anywhere; }
.body p:first-child { margin-top: .35rem; }
.body img, .body video { max-width: 100%; max-height: 32rem; }
.attachment { display: block; margin-top: .5rem; }
.dropzone { border: 2px dashed #888; padding: .75rem; }
.search-results article { padding: .75rem 0; border-bottom: 1px solid #ddd; }
.search-form { display: grid; grid-template-columns: 1fr auto auto auto auto; gap: .5rem; }
.error { color: #b00020; }
@media (max-width: 44rem) {
  .layout, .auth-grid { grid-template-columns: 1fr; }
  .search-form { grid-template-columns: 1fr; }
}
@media (prefers-color-scheme: dark) {
  body { background: #171717; color: #eee; }
  a { color: #65b9df; }
  .sidebar, .chat, .panel { background: #292929; }
  .message, .search-results article { border-color: #555; }
  .author time { color: #aaa; }
}
"#;

pub fn escape_html(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#x27;")
}

pub fn markdown_to_html(markdown: &str) -> String {
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_SMART_PUNCTUATION;
    let parser = Parser::new_ext(markdown, options);
    let mut rendered = String::new();
    html::push_html(&mut rendered, parser);
    Builder::default().clean(&rendered).to_string()
}

fn shell(title: &str, body: String) -> String {
    format!(
        r#"<!doctype html><html lang="en"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>{title} · cheep</title><style>{CSS}</style></head><body>{body}
<script src="/htmx.js"></script><script src="/sse.js"></script></body></html>"#,
        title = escape_html(title),
        body = body,
        CSS = CSS,
    )
}

fn header(user: &User) -> String {
    let picture = user
        .picture
        .as_deref()
        .map(|path| format!(r#"<img src="/uploads/{}" alt="">"#, escape_html(path)))
        .unwrap_or_default();
    format!(
        r#"<header><h1><a href="/threads/1">cheep</a></h1>{picture}
<span>{}</span><nav><a href="/search">Search</a><a href="/settings">Settings</a>
<form action="/logout" method="post"><button>Log out</button></form></nav></header>"#,
        escape_html(&user.name)
    )
}

pub fn render_landing() -> String {
    shell(
        "Welcome",
        r#"<main class="auth"><h1>cheep</h1><div class="auth-grid">
<section class="panel"><h2>Log in</h2><form action="/login" method="post">
<input name="email" type="email" required placeholder="Email">
<input name="password" type="password" required placeholder="Password">
<button>Log in</button></form></section>
<section class="panel"><h2>Register</h2><form action="/register" method="post">
<input name="name" required maxlength="100" placeholder="Name">
<input name="email" type="email" required placeholder="Email">
<input name="password" type="password" required minlength="8" maxlength="128" placeholder="Password">
<input name="password_confirm" type="password" required minlength="8" maxlength="128" placeholder="Confirm password">
<button>Register</button></form></section></div></main>"#.into(),
    )
}

pub fn render_login(error: Option<&str>) -> String {
    let error = error
        .map(|value| format!(r#"<p class="error">{}</p>"#, escape_html(value)))
        .unwrap_or_default();
    shell(
        "Log in",
        format!(
            r#"<main class="auth panel"><h1>Log in</h1>{error}
<form action="/login" method="post"><input name="email" type="email" required placeholder="Email">
<input name="password" type="password" required placeholder="Password"><button>Log in</button></form>
<p><a href="/register">Register</a></p></main>"#
        ),
    )
}

pub fn render_register(error: Option<&str>) -> String {
    let error = error
        .map(|value| format!(r#"<p class="error">{}</p>"#, escape_html(value)))
        .unwrap_or_default();
    shell(
        "Register",
        format!(
            r#"<main class="auth panel"><h1>Register</h1>{error}
<form action="/register" method="post"><input name="name" required maxlength="100" placeholder="Name">
<input name="email" type="email" required placeholder="Email">
<input name="password" type="password" required minlength="8" maxlength="128" placeholder="Password">
<input name="password_confirm" type="password" required minlength="8" maxlength="128" placeholder="Confirm password">
<button>Register</button></form><p><a href="/login">Log in</a></p></main>"#
        ),
    )
}

fn thread_tree(threads: &[Thread], current: i64) -> String {
    let mut output = String::new();
    for thread in threads {
        let mut depth = 0;
        let mut parent = thread.parent_id;
        while let Some(id) = parent {
            depth += 1;
            parent = threads
                .iter()
                .find(|item| item.id == id)
                .and_then(|item| item.parent_id);
            if depth > threads.len() {
                break;
            }
        }
        output.push_str(&format!(
            r#"<a class="{}" style="padding-left:{}rem" href="/threads/{}">{}</a>"#,
            if thread.id == current { "current" } else { "" },
            depth,
            thread.id,
            escape_html(&thread.name)
        ));
    }
    output
}

fn thread_options(threads: &[Thread]) -> String {
    threads
        .iter()
        .map(|thread| {
            format!(
                r#"<option value="{}">{}</option>"#,
                thread.id,
                escape_html(&thread.name)
            )
        })
        .collect()
}

fn attachment_html(message: &Message) -> String {
    message
        .attachments
        .iter()
        .map(|attachment| {
            let url = format!("/uploads/{}/{}", message.id, attachment.filename);
            let escaped_url = escape_html(&url);
            let name = escape_html(&attachment.original_name);
            if attachment.content_type.starts_with("image/") {
                format!(r#"<img class="attachment" src="{escaped_url}" alt="{name}">"#)
            } else if attachment.content_type.starts_with("video/") {
                format!(r#"<video class="attachment" controls src="{escaped_url}"></video>"#)
            } else {
                format!(r#"<a class="attachment" href="{escaped_url}">{name}</a>"#)
            }
        })
        .collect()
}

pub fn message_html(message: &Message) -> String {
    let picture = message
        .author_picture
        .as_deref()
        .map(|path| format!(r#"<img src="/uploads/{}" alt="">"#, escape_html(path)))
        .unwrap_or_default();
    format!(
        r#"<article class="message" id="message-{}"><div class="author">{picture}
<strong>{}</strong><time>{}</time></div><div class="body">{}</div>{}</article>"#,
        message.id,
        escape_html(&message.author_name),
        escape_html(&message.created_at),
        markdown_to_html(&message.content),
        attachment_html(message)
    )
}

fn older_sentinel(thread_id: i64, before: Option<i64>) -> String {
    before
        .map(|id| {
            format!(
                r#"<div id="older-messages" hx-get="/threads/{thread_id}/messages?before={id}"
hx-trigger="revealed" hx-swap="outerHTML"></div>"#
            )
        })
        .unwrap_or_default()
}

pub fn render_chat(
    user: &User,
    thread: &Thread,
    threads: &[Thread],
    messages: &[Message],
    target: Option<i64>,
) -> String {
    let message_html = messages.iter().map(message_html).collect::<String>();
    let oldest = messages.first().map(|message| message.id);
    let target_script = target
        .map(|id| {
            format!(
                r#"<script>document.getElementById('message-{id}')?.scrollIntoView();</script>"#
            )
        })
        .unwrap_or_default();
    let drop_script = r#"<script>
const dropzone=document.querySelector('.dropzone');
const fileInput=dropzone?.querySelector('input[type=file]');
dropzone?.addEventListener('dragover', event=>event.preventDefault());
dropzone?.addEventListener('drop', event=>{
  event.preventDefault();
  if(fileInput) fileInput.files=event.dataTransfer.files;
});
</script>"#;

    shell(
        &thread.name,
        format!(
            r#"<main>{header}<div class="layout"><aside class="sidebar"><h2>Threads</h2>
{}
<form action="/threads" method="post"><input name="name" required maxlength="100" placeholder="New thread">
<select name="parent">{}</select><button>Create thread</button></form></aside>
<section class="chat"><h2>{}</h2><div id="messages" hx-ext="sse"
sse-connect="/events?thread_id={}" sse-swap="message" hx-swap="beforeend">
{}{} </div>
<form action="/threads/{}/messages" method="post" enctype="multipart/form-data">
<textarea name="message" required maxlength="4096" placeholder="Write a message"></textarea>
<div class="dropzone">Drop files here or <input type="file" name="files" multiple></div>
<button>Send</button></form></section></div>{target_script}{drop_script}</main>"#,
            thread_tree(threads, thread.id),
            thread_options(threads),
            escape_html(&thread.name),
            thread.id,
            message_html,
            older_sentinel(thread.id, oldest),
            thread.id,
            header = header(user),
            target_script = target_script,
            drop_script = drop_script,
        ),
    )
}

pub fn render_older(thread_id: i64, messages: &[Message]) -> String {
    let message_html = messages.iter().map(message_html).collect::<String>();
    let oldest = messages.first().map(|message| message.id);
    format!("{message_html}{}", older_sentinel(thread_id, oldest))
}

pub fn render_settings(user: &User, error: Option<&str>) -> String {
    let error = error
        .map(|value| format!(r#"<p class="error">{}</p>"#, escape_html(value)))
        .unwrap_or_default();
    let picture = user
        .picture
        .as_deref()
        .map(|path| {
            format!(
                r#"<img src="/uploads/{}" alt="Profile picture">"#,
                escape_html(path)
            )
        })
        .unwrap_or_default();
    shell(
        "Settings",
        format!(
            r#"<main>{header}<section class="panel"><h2>Profile</h2>{error}{picture}
<form action="/settings/profile" method="post" enctype="multipart/form-data">
<input name="name" required maxlength="100" value="{name}">
<input name="picture" type="file" accept="image/*"><button>Save profile</button></form>
<h2>Change password</h2><form action="/settings/password" method="post">
<input name="current_password" type="password" required placeholder="Current password">
<input name="new_password" type="password" required minlength="8" maxlength="128" placeholder="New password">
<input name="password_confirm" type="password" required minlength="8" maxlength="128" placeholder="Confirm password">
<button>Change password</button></form></section></main>"#,
            header = header(user),
            name = escape_html(&user.name)
        ),
    )
}

pub fn render_search(
    user: &User,
    query: &str,
    mode: &str,
    from: &str,
    to: &str,
    results: &[SearchResult],
) -> String {
    let result_html = results.iter().map(|result| {
        format!(
            r#"<article><a href="/threads/{thread_id}?message={id}">{thread_name} · {created_at}</a>
<div>{excerpt}</div></article>"#,
            thread_id = result.thread_id,
            id = result.id,
            thread_name = escape_html(&result.thread_name),
            created_at = escape_html(&result.created_at),
            excerpt = escape_html(&result.content)
        )
    }).collect::<String>();
    let regex_selected = if mode == "regex" { " selected" } else { "" };
    let full_text_selected = if mode == "fulltext" { " selected" } else { "" };

    shell(
        "Search",
        format!(
            r#"<main>{header}<section class="panel"><h2>Search messages</h2>
<form class="search-form" action="/search" method="get">
<input name="q" value="{query}" required placeholder="Search message bodies">
<select name="mode"><option value="regex"{regex_selected}>Regex</option>
<option value="fulltext"{full_text_selected}>Full text</option></select>
<input name="from" type="date" value="{from}">
<input name="to" type="date" value="{to}"><button>Search</button></form>
<div class="search-results">{result_html}</div></section></main>"#,
            header = header(user),
            query = escape_html(query),
            regex_selected = regex_selected,
            full_text_selected = full_text_selected,
            from = escape_html(from),
            to = escape_html(to),
            result_html = result_html,
        ),
    )
}
