use ammonia::Builder;
use pulldown_cmark::{Options, Parser, html};
use regex::{Regex, RegexBuilder};

use crate::db::{Emoji, Message, SearchResult, Thread, User};

const CSS: &str = r#"
:root { color-scheme: light dark; font-family: sans-serif; }
* { box-sizing: border-box; }
body { margin: 0; height: 100vh; overflow: hidden; background: #f4f4f4; color: #222; }
a { color: #075c88; }
main { max-width: 72rem; height: 100vh; margin: 0 auto; padding: .75rem; }
header { display: flex; align-items: center; gap: .6rem; margin-bottom: .65rem; }
header h1 { margin: 0; font-size: 1.35rem; }
header nav { margin-left: auto; display: flex; gap: .65rem; align-items: center; }
.quick-search-wrap { position: relative; width: min(22rem, 35vw); margin-inline: auto; }
.quick-search { display: flex; margin: 0; }
.quick-search input { width: 100%; min-width: 0; }
#quick-results { position: absolute; z-index: 20; top: calc(100% + .35rem); right: 0;
  width: min(34rem, 80vw); max-height: 70vh; overflow: auto; padding: .65rem;
  background: #fff; border: 1px solid #bbb; border-radius: .35rem;
  box-shadow: 0 .35rem 1rem #0004; animation: fade-in .15s ease; }
#quick-results:empty { display: none; }
header img, .author img { width: 1.65rem; height: 1.65rem; border-radius: 50%; object-fit: cover; }
.header-profile { margin-left: auto; position: relative; }
.header-profile summary { display:flex; align-items:center; gap:.35rem;
  list-style:none; cursor:pointer; }
.header-profile summary img { width: 2.2rem; height: 2.2rem; }
.header-profile nav { position: absolute; right: 0; top: 2.4rem; z-index: 30;
  display: grid; min-width: 10rem; padding: .45rem; background: #fff;
  border: 1px solid #bbb; border-radius: .35rem; box-shadow: 0 .25rem .75rem #0004; }
.header-profile nav a, .header-profile nav button { display: block; width: 100%;
  padding: .35rem; text-align: left; border: 0; background: transparent; }
.layout { display: grid; grid-template-columns: 12rem minmax(0, 1fr); gap: .65rem;
  height: calc(100vh - 3.8rem); }
.sidebar, .chat, .panel { background: #fff; padding: .75rem; border-radius: .35rem; }
.sidebar { display: flex; flex-direction: column; overflow: hidden; }
#thread-list { display: flex; flex: 1; min-height: 0; flex-direction: column; }
.thread-scroll { flex: 1; min-height: 0; overflow-y: auto; }
.sidebar-bottom { flex: none; padding-top: .45rem; }
.archived-section { margin-top: .45rem; }
.archived-section summary { cursor: pointer; padding: .35rem 0; }
.chat { display: flex; flex-direction: column; min-height: 0; }
.chat h2 { margin: 0 0 .45rem; }
#messages { flex: 1; min-height: 0; overflow-y: auto; }
.sidebar h2 { margin: 0 0 .35rem; font-size: 1rem; }
.thread-row { display: flex; align-items: center; position: relative; }
.thread-row>a { flex:0 1 auto; width:calc(100% - 6rem); padding:.25rem .15rem;
  text-decoration:none; overflow:hidden; text-overflow:ellipsis; }
.username { border: 0; background: transparent; padding: 0; font-weight: bold; color: inherit; }
.thread-row.unread>a { font-weight: 700; }
.thread-row.muted>a { opacity: .55; }
.thread-row.current>a { color:#075c88; }
.thread-row.current { background: #d8efff; border-radius:.25rem; }
.thread-row details { position: relative; }
.thread-actions { position:absolute; right:.15rem; display:flex; align-items:center;
  padding:.1rem; border-radius:.25rem; background:#000b; opacity:0;
  transition:opacity .15s ease; z-index:2; pointer-events:none; }
.thread-actions button, .thread-actions summary { pointer-events:auto; }
.thread-row:hover .thread-actions, .thread-actions:focus-within { opacity: 1; }
.thread-actions form { display: block; }
.thread-actions button { border: 0; background: transparent; padding: .2rem .35rem; }
.thread-row summary { opacity: 0; cursor: pointer; padding: .2rem .35rem; list-style: none; }
.thread-row:hover summary, .thread-row details[open] summary { opacity: 1; }
.thread-row details form { position: absolute; z-index: 5; right: 0; top: 1.7rem; width: 13rem;
  background: #fff; border: 1px solid #bbb; padding: .55rem; border-radius: .35rem;
  box-shadow: 0 .25rem .75rem #0003; opacity: 1; transition: opacity .15s ease;
}
.thread-row details form { right: auto; left: 0; max-width: calc(100vw - 2rem); }
.thread-row details form input { width: 100%; }

.thread-row details[open] form { animation: fade-in .15s ease; }
form { display: grid; gap: .55rem; }
input, textarea, select, button { font: inherit; padding: .55rem; }
textarea { resize: vertical; }
button { cursor: pointer; }
.auth { max-width: 28rem; margin: 3rem auto; }
.auth-grid { display: grid; grid-template-columns: 1fr 1fr; gap: .75rem; }
.users-table-wrap { overflow-x: auto; }
.users-table { width:100%; border-collapse:collapse; text-align:left; }
.users-table th, .users-table td { padding:.35rem .5rem; border-bottom:1px solid #ddd; }
.users-table th { font-size:.8rem; color:#666; }
.users-table .avatar { width:2rem; height:2rem; border-radius:50%; object-fit:cover; display:block; }
.users-table .avatar-placeholder { background:#ddd; }
.user-actions { display:flex; gap:.2rem; }
.user-actions form { display:inline; }
.user-actions button { padding:.25rem .4rem; border:0; background:transparent; font-size:1.1rem; }
.message { position: relative; padding: .38rem 0; }
.message { display:grid; grid-template-columns:3.2rem minmax(0,1fr); gap:.55rem; }
.message-avatar { grid-column:1; grid-row:1; }
.message-avatar img { width:3rem; height:3rem; border-radius:50%; object-fit:cover; }
.message-main { grid-column:2; min-width:0; }
.message:hover { z-index:50; }
.message.target { background: #fff4b8; outline: 2px solid #d3a400; }
.author { display: flex; align-items: center; gap: .35rem; font-size: .82rem; }
.author time { color: #777; }
.body { overflow-wrap: anywhere; }
.body p { margin: .18rem 0; }
.body img, .body video { max-width:100%; width:auto; height:auto; max-height:32rem; }
.attachment img { max-width:100%; height:auto; }
.attachment { display: block; margin-top: .35rem; }
.message-actions { position: absolute; right: 0; top: .15rem; display: flex; gap: .15rem;
  opacity: 0; transition: opacity .15s ease; }
.message:hover .message-actions, .message-actions:focus-within { opacity: 1; }
.message-actions button, .message-actions summary { border: 0; background: transparent; padding: .15rem .3rem; }
.message-actions details { position: relative; }
.message-actions details form { position: absolute; right: 0; top: 1.35rem; z-index: 5;
  width: 11rem; background: #fff; border: 1px solid #bbb; padding: .45rem;
  border-radius: .35rem; box-shadow: 0 .2rem .7rem #0003; }
.message-actions details[open] form { animation: fade-in .15s ease; }
.reaction-picker { position: relative; }
.message-actions { z-index: 30; }
.reaction-picker summary { cursor: pointer; list-style: none; }
.reaction-popup { position: fixed; z-index: 100;
  width: 16rem; padding: .45rem; background: #fff; border: 1px solid #bbb;
  border-radius: .35rem; box-shadow: 0 .25rem .75rem #0004;
  animation: fade-in .15s ease; }
.reaction-popup:popover-open { display: block; }
.reaction-popup input { width: 100%; margin-bottom: .35rem; }
.reaction-options { max-height: 15rem; overflow-y: auto; display: grid; gap: .2rem; }
.reaction-choice { display: flex; align-items: center; gap: .35rem; width: 100%;
  text-align: left; background: transparent; border: 0; }
.reaction-choice img { width: 1.25rem; height: 1.25rem; object-fit: contain; }
.reaction { position: relative; transition: transform .15s ease, background .15s ease; }
.reaction.bump { animation: reaction-bump .22s ease; }
.reaction:hover .reactor-popup, .reaction:focus-within .reactor-popup { display: block; }
.reactor-popup { display: none; position: absolute; z-index: 70; left: 0; bottom: 1.5rem;
  min-width: 8rem; padding: .35rem; background: #fff; border: 1px solid #bbb;
  border-radius: .35rem; box-shadow: 0 .25rem .75rem #0004; }
.reactor { display:flex; align-items:center; gap:.35rem; padding:.15rem 0; }
.reactor-avatar { width:1.35rem; height:1.35rem; border-radius:50%; object-fit:cover; }
.reaction.mine { background:#d8efff; border-color:#075c88; color:#075c88; }
.tag-pip { display: inline-block; width: .45rem; height: .45rem; margin-right: .35rem;
  border-radius: 50%; background: #d40000; }
.tagged-mention { color: #d40000; font-weight: 700; }
.reactions { display: flex; gap: .25rem; margin-top: .2rem; }
.reaction { border: 1px solid #bbb; border-radius: 1rem; padding: .1rem .4rem; background: transparent; }
.reaction img { width: 1.1rem; height: 1.1rem; vertical-align: middle; }
.composer { position:relative; width:100%; margin-top:.55rem; display:grid;
  grid-template-columns: 3.45rem minmax(0,1fr); align-items: end; }
.composer-picture { width: 3rem; height: 3rem; object-fit: cover; border-radius: 50%;
  align-self: end; margin-right: .45rem; }
.composer textarea { grid-column:2; width:100%; min-height:2.45rem; max-height:10rem;
  padding:.55rem 5.4rem .55rem .55rem; line-height:1.25; }
.composer .overlay { position: absolute; right: .35rem; bottom: .35rem; display: flex; gap: .25rem; }
.composer .overlay button, .composer .overlay label { padding: .25rem .45rem; cursor: pointer; }
.composer .overlay input { display: none; }
.attachment-preview { grid-column:2; display:flex; gap:.35rem; margin-top:.35rem; }
.attachment-preview img { width:4rem; height:4rem; object-fit:cover; border-radius:.25rem; }
.search-results article { padding: .35rem 0; }
.search-result mark, #quick-results mark { background: #ffe45e; color: #111; }
.search-form { display: grid; grid-template-columns: 1fr auto auto auto auto; gap: .45rem; }
.custom-dates { display: grid; grid-template-columns: 1fr 1fr; gap: .45rem; }
.error { color: #b00020; }
.leaderboard { display: grid; gap: .35rem; }
.leaderboard article { display: grid; grid-template-columns: 2rem 2.5rem 8rem 1fr 3rem;
  align-items: center; gap: .45rem; padding: .35rem; border-bottom: 1px solid #bbb; }
.leaderboard img { width: 2.5rem; height: 2.5rem; object-fit: contain; }
.leaderboard .bar { height: .55rem; background: #ddd; border-radius: .35rem; overflow: hidden; }
.leaderboard .bar span { display: block; height: 100%; background: #075c88; }
.custom-emoji-grid { display: grid; grid-template-columns: repeat(auto-fill,minmax(7rem,1fr)); gap: .45rem; }
.custom-emoji-grid article { display: grid; justify-items: center; padding: .45rem;
  border: 1px solid #bbb; border-radius: .35rem; }
.custom-emoji-grid img { width: 3rem; height: 3rem; object-fit: contain; }
.custom-emoji-grid form { display:block; }
.settings-panel { max-width:42rem; margin:0 auto; }
.settings-panel form { max-width:32rem; }
.settings-panel label { display:grid; gap:.25rem; }
.settings-panel input, .settings-panel button { width:100%; }
@keyframes fade-in { from { opacity: 0; } to { opacity: 1; } }
@keyframes slide-up { from { opacity: 0; transform: translateY(.7rem); } to { opacity: 1; transform: translateY(0); } }
@keyframes slide-in-bottom { from { opacity: 0; transform: translateY(2rem); } to { opacity: 1; transform: translateY(0); } }
@keyframes reaction-bump { 0% { transform: scale(1); } 55% { transform: scale(1.18); } 100% { transform: scale(1); } }
::view-transition-new(*) { animation: slide-up .22s ease-out; }
::view-transition-new(message-new) { animation: slide-in-bottom .22s ease-out; }
::view-transition-old(*) { animation: fade-in .12s ease-out reverse; }
@media (max-width: 44rem) {
  .layout, .auth-grid { grid-template-columns: 1fr; }
  .search-form { grid-template-columns: 1fr; }
  .sidebar { padding: .55rem; }
  .layout { height: auto; }
  body { overflow: auto; }
  main { height: auto; }
  #messages { max-height: 65vh; }
  .quick-search-wrap { width: calc(100vw - 2rem); margin: 0; }
  header { flex-wrap: wrap; }
  header nav { margin-left: 0; }
}
.reactor-popup, .reactor-popup .reactor { color:#fff; }
@media (prefers-color-scheme: dark) {
  body { background: #171717; color: #eee; }
  a { color: #65b9df; }
  .sidebar, .chat, .panel { background: #292929; }
  #quick-results { background: #292929; border-color: #555; }
  .thread-row.current>a { color:#65b9df; }
  .thread-row details form, .message-actions details form { background: #292929; border-color: #555; }
  .reaction-popup { background: #292929; border-color: #555; }
  .header-profile nav, .reactor-popup { background: #292929; border-color: #555; }
  .users-table th { color:#bbb; }
  .users-table th, .users-table td { border-color:#555; }
  .author time { color: #aaa; }
  .message.target { background: #604d00; outline-color: #e1b900; }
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

fn picture_url(path: &str) -> String {
    if path.starts_with("http://") || path.starts_with("https://") {
        path.to_owned()
    } else {
        format!("/uploads/{path}")
    }
}

fn shell(title: &str, body: String) -> String {
    let scripts = r#"
<script src="/htmx.js"></script><script src="/sse.js"></script>
<script>
const activeEventSources=new Set();
document.addEventListener('htmx:sseOpen',e=>{
  if(e.detail?.source){activeEventSources.add(e.detail.source);}
});
document.addEventListener('htmx:sseClose',e=>{
  if(e.detail?.source){activeEventSources.delete(e.detail.source);}
});
window.addEventListener('beforeunload',()=>{
  for(const source of activeEventSources){source.close();}
  activeEventSources.clear();
});
let messageScrollTop=0;
document.addEventListener('htmx:beforeSwap',event=>{
  if(event.target?.closest?.('.message')){
    messageScrollTop=document.getElementById('messages').scrollTop;
  }
});
document.addEventListener('htmx:afterSwap',event=>{
  const pane=document.getElementById('messages');
  if(event.target?.closest?.('.message')){
    pane.scrollTop=messageScrollTop;
  }else if(event.target===pane){
    pane.scrollTop=pane.scrollHeight;
  }
  event.target?.querySelectorAll?.('.reaction').forEach(reaction=>{
    reaction.classList.remove('bump');
    void reaction.offsetWidth;
    reaction.classList.add('bump');
  });
});
</script>
<script>
const emojiCatalog=JSON.parse(document.getElementById('emoji-catalog')?.textContent||'[]');
const recentReactions=JSON.parse(localStorage.getItem('cheep-reactions')||'[]');
function renderReactionChoices(popup,filter=''){
  const options=popup.querySelector('.reaction-options');
  options.replaceChildren();
  const term=filter.toLowerCase();
  const recent=new Set(recentReactions);
  const shown=emojiCatalog
    .filter(e=>e.name.toLowerCase().includes(term)||e.unicode?.includes(term))
    .sort((a,b)=>Number(recent.has(b.id))-Number(recent.has(a.id))||a.name.localeCompare(b.name));
  for(const emoji of shown.slice(0,100)){
    const button=document.createElement('button');
    button.type='button';button.className='reaction-choice';button.dataset.emojiId=emoji.id;
    if(emoji.unicode){button.append(document.createTextNode(emoji.unicode+' '));}
    else if(emoji.filename){
      const image=document.createElement('img');
      image.src='/uploads/reactions/'+emoji.filename;image.alt='';
      button.append(image);
    }
    button.append(document.createTextNode(emoji.name));
    options.append(button);
  }
}
document.addEventListener('toggle',event=>{
  if(event.target.matches('.reaction-picker')&&event.target.open){
    const popup=event.target.querySelector('.reaction-popup');
    renderReactionChoices(popup);
    const rect=event.target.querySelector('summary').getBoundingClientRect();
    popup.style.left=Math.max(8,Math.min(rect.left,innerWidth-popup.offsetWidth-8))+'px';
    popup.style.top=(rect.bottom+4)+'px';
    popup.style.right='auto';
    popup.style.inset='auto';
    popup.style.margin='0';
    popup.showPopover();
    popup.querySelector('input').focus();
  }
},true);
document.addEventListener('input',event=>{
  if(event.target.matches('.reaction-popup input')){
    renderReactionChoices(event.target.closest('.reaction-popup'),event.target.value);
  }
});
document.addEventListener('click',async event=>{
  const reaction=event.target.closest('.reaction[data-emoji-id]');
  if(reaction && !event.target.closest('.reactor-popup')){
    const id=Number(reaction.dataset.emojiId);
    const body=new URLSearchParams({emoji_id:String(id)});
    await fetch('/messages/'+reaction.dataset.messageId+'/react',{
      method:'POST',headers:{'Content-Type':'application/x-www-form-urlencoded'},body
    });
    document.addEventListener('click',event=>{
      const button=event.target.closest('.thread-fold');
      if(!button)return;
      const row=button.closest('.thread-row');
      const depth=Number(row.dataset.depth);
      const folded=button.dataset.folded==='true';
      let next=row.nextElementSibling;
      while(next && Number(next.dataset.depth)>depth){
        next.hidden=!folded;
        next=next.nextElementSibling;
      }
      button.dataset.folded=folded?'false':'true';
      button.textContent=folded?'▾':'▸';
    });
    reaction.classList.remove('bump');
    void reaction.offsetWidth;
    reaction.classList.add('bump');
    return;
  }
  const choice=event.target.closest('.reaction-choice');
  if(!choice)return;
  const picker=choice.closest('.reaction-picker');
  const id=Number(choice.dataset.emojiId);
  const body=new URLSearchParams({emoji_id:String(id)});
  const response=await fetch('/messages/'+picker.dataset.messageId+'/react',{
    method:'POST',headers:{'Content-Type':'application/x-www-form-urlencoded'},body
  });
  if(response.ok){
    const updated=[id,...recentReactions.filter(x=>x!==id)].slice(0,12);
    recentReactions.splice(0,recentReactions.length,...updated);
    localStorage.setItem('cheep-reactions',JSON.stringify(updated));
    const popup=picker.querySelector('.reaction-popup');
    if(popup.matches(':popover-open')) popup.hidePopover();
    picker.removeAttribute('open');
  }
});
</script>"#;
    format!(
        r#"<!doctype html><html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>{} · cheep</title><style>{CSS}</style></head><body>{body}
{scripts}</body></html>"#,
        escape_html(title),
        body = body,
        CSS = CSS,
        scripts = scripts
    )
}

fn header(user: &User) -> String {
    let picture = user
        .picture
        .as_deref()
        .map(|p| format!(r#"<img src="{}" alt="">"#, escape_html(&picture_url(p))))
        .unwrap_or_default();
    format!(
        r#"<header><a href="/threads/1"><h1>cheep 🐤</h1></a>
{quick}<nav><a href="/search">Advanced Search</a></nav>
<details class="header-profile"><summary title="Account">{picture}<span>{name}</span></summary>
<nav><a href="/settings">Settings</a><a href="/users">Users</a><a href="/reactions">Custom reacts</a>
<form action="/logout" method="post"><button>Log out</button></form></nav></details></header>"#,
        quick = quick_search(),
        name = escape_html(&user.name)
    )
}

pub fn render_waiting() -> String {
    shell("Waiting for verification", r#"<main class="auth panel"><h1>Waiting for verification</h1><p>Waiting for verification - an admin must approve your account</p><form action="/logout" method="post"><button>Log out</button></form></main>"#.into())
}

pub fn render_landing() -> String {
    shell("Welcome", r#"<main class="auth"><h1>cheep</h1><div class="auth-grid">
<section class="panel"><h2>Log in</h2><form action="/login" method="post"><input name="email" type="email" required placeholder="Email"><input name="password" type="password" required placeholder="Password"><button>Log in</button></form></section>
<section class="panel"><h2>Register</h2><form action="/register" method="post"><input name="name" required maxlength="100" placeholder="Name"><input name="email" type="email" required placeholder="Email"><input name="password" type="password" required minlength="8" maxlength="128" placeholder="Password"><input name="password_confirm" type="password" required minlength="8" maxlength="128" placeholder="Confirm password"><button>Register</button></form></section></div></main>"#.into())
}

pub fn render_login(error: Option<&str>) -> String {
    let error = error
        .map(|v| format!(r#"<p class="error">{}</p>"#, escape_html(v)))
        .unwrap_or_default();
    shell(
        "Log in",
        format!(
            r#"<main class="auth panel"><h1>Log in</h1>{error}<form action="/login" method="post"><input name="email" type="email" required placeholder="Email"><input name="password" type="password" required placeholder="Password"><button>Log in</button></form><p><a href="/register">Register</a></p></main>"#
        ),
    )
}

pub fn render_register(error: Option<&str>) -> String {
    let error = error
        .map(|v| format!(r#"<p class="error">{}</p>"#, escape_html(v)))
        .unwrap_or_default();
    shell(
        "Register",
        format!(
            r#"<main class="auth panel"><h1>Register</h1>{error}<form action="/register" method="post"><input name="name" required maxlength="100" placeholder="Name"><input name="email" type="email" required placeholder="Email"><input name="password" type="password" required minlength="8" maxlength="128" placeholder="Password"><input name="password_confirm" type="password" required minlength="8" maxlength="128" placeholder="Confirm password"><button>Register</button></form><p><a href="/login">Log in</a></p></main>"#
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
        active.push_str(&format!(
            r#"<div class="thread-row {} {} {}" data-depth="{depth}" data-thread-id="{id}"
style="padding-left:{depth}rem">
<a href="/threads/{id}">{tagged}{name}</a><span class="thread-actions">
<button class="thread-fold" type="button" data-folded="false" title="Fold subtree">▾</button>
<form action="/threads/{id}/mute" method="post"><button title="{mute_title}">{mute_icon}</button></form>
<form action="/threads/{id}/archive" method="post"><button title="Archive thread">▾</button></form>
<details><summary title="Create child thread">+</summary>
<form action="/threads" method="post"><input name="name" required maxlength="100" placeholder="Thread name">
<input type="hidden" name="parent" value="{id}"><button>Create thread</button></form></details></span></div>"#,
            if thread.id == current { "current" } else { "" },
            if thread.unread { "unread" } else { "" },
            if thread.muted { "muted" } else { "" },
            depth = depth,
            id = thread.id,
            name = escape_html(&thread.name),
            mute_title = if thread.muted { "Unmute thread" } else { "Mute thread" },
            mute_icon = if thread.muted { "🔊" } else { "🔇" }
            ,
            tagged = tagged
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
        r#"<div class="thread-scroll">{active}</div>
<div class="sidebar-bottom"><details class="archived-section"><summary>Archived threads</summary>
<div id="archived-threads">{archived_output}</div></details>
<form action="/threads/read" method="post" hx-post="/threads/read" hx-swap="none">
<button>Mark all read</button></form></div>"#
    )
}

pub fn render_archived_fragment(threads: &[Thread], next_offset: i64, has_more: bool) -> String {
    let mut output = String::new();
    for thread in threads {
        output.push_str(&format!(
            r#"<div class="thread-row {}"><a href="/threads/{id}">{name}</a>
<span class="thread-actions"><form action="/threads/{id}/archive" method="post">
<button title="Unarchive thread">▴</button></form></span></div>"#,
            "",
            id = thread.id,
            name = escape_html(&thread.name)
        ));
    }
    if has_more {
        output.push_str(&format!(
            r#"<button hx-get="/threads/archived?offset={next_offset}"
hx-target="this" hx-swap="outerHTML">Load more...</button>"#
        ));
    }
    output
}

fn markdown_to_html(
    markdown: &str,
    custom_emojis: &[Emoji],
    highlight: Option<(&str, &str)>,
    tag_name: Option<&str>,
) -> String {
    let mut markdown = markdown.to_owned();
    for emoji in custom_emojis {
        markdown = markdown.replace(
            &format!(":{}:", emoji.name),
            &format!(
                r#"<img class="custom-emoji" src="/uploads/reactions/{}" alt=":{}:" title=":{}:">"#,
                escape_html(emoji.filename.as_deref().unwrap_or_default()),
                escape_html(&emoji.name),
                escape_html(&emoji.name)
            ),
        );
    }
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_SMART_PUNCTUATION;
    let mut rendered = String::new();
    html::push_html(&mut rendered, Parser::new_ext(&markdown, options));
    let mut rendered = Builder::default().clean(&rendered).to_string();
    if let Some(name) = tag_name
        && let Ok(regex) = RegexBuilder::new(&format!(r"(?i)@{}", regex::escape(name))).build()
    {
        rendered = regex
            .replace_all(
                &rendered,
                &format!(
                    r#"<span class="tagged-mention">@{}</span>"#,
                    escape_html(name)
                ),
            )
            .to_string();
    }
    highlight
        .and_then(|(query, mode)| highlight_regex(query, mode))
        .map(|regex| highlight_html(&rendered, &regex))
        .unwrap_or(rendered)
}

fn highlight_regex(query: &str, mode: &str) -> Option<Regex> {
    let pattern = if mode == "fulltext" {
        query
            .split_whitespace()
            .filter(|term| !matches!(*term, "AND" | "OR" | "NOT"))
            .collect::<Vec<_>>()
            .join("|")
    } else {
        query.to_owned()
    };
    if pattern.is_empty() {
        return None;
    }
    RegexBuilder::new(&pattern)
        .case_insensitive(true)
        .build()
        .ok()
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
                let picture = reactor.picture.as_deref().map(|path| {
                    format!(
                        r#"<img class="reactor-avatar" src="{}" alt="">"#,
                        escape_html(&picture_url(path))
                    )
                }).unwrap_or_default();
                format!(
                    r#"<span class="reactor">{picture}<span>{}</span></span>"#,
                    escape_html(&reactor.name)
                )
            }).collect::<String>();
            let mine = if reaction.mine { " mine" } else { "" };
            format!(
                r#"<span class="reaction{mine}" tabindex="0" data-emoji-id="{emoji_id}" data-message-id="{message_id}">{icon} {count}<span class="reactor-popup">{reactors}</span></span>"#,
                emoji_id = reaction.emoji_id,
                message_id = message.id,
                count = reaction.count
            )
        })
        .collect()
}

fn reaction_picker(message: &Message) -> String {
    format!(
        r#"<details class="reaction-picker" data-message-id="{id}"><summary title="React">☺</summary>
<div class="reaction-popup" popover="auto"><input placeholder="Filter reactions" autocomplete="off">
<div class="reaction-options"></div></div></details>"#,
        id = message.id
    )
}

pub fn message_html(
    message: &Message,
    user: &User,
    custom_emojis: &[Emoji],
    target: bool,
) -> String {
    message_html_inner(message, user, custom_emojis, target, None, false)
}

pub fn live_message_html(message: &Message, user: &User, custom_emojis: &[Emoji]) -> String {
    message_html_inner(message, user, custom_emojis, false, None, true)
}

fn message_html_inner(
    message: &Message,
    user: &User,
    custom_emojis: &[Emoji],
    target: bool,
    highlight: Option<(&str, &str)>,
    new_message: bool,
) -> String {
    let picture = message
        .author_picture
        .as_deref()
        .map(|p| format!(r#"<img src="{}" alt="">"#, escape_html(&picture_url(p))))
        .unwrap_or_default();
    let edit = if message.author_id == Some(user.id) {
        format!(
            r##"<a href="/messages/{id}/edit" title="Edit" hx-get="/messages/{id}/edit"
        hx-target="#message-{id}" hx-swap="outerHTML">✎</a>"##,
            id = message.id
        )
    } else {
        String::new()
    };
    let delete = if message.author_id == Some(user.id) || user.role == "admin" {
        format!(
            r#"<form action="/messages/{}/delete" method="post"><button title="Delete">×</button></form>"#,
            message.id
        )
    } else {
        String::new()
    };
    let attachments = message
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
        .collect::<String>();
    format!(
        r#"<article class="message {target_class}" id="message-{id}"
sse-swap="replace-message-{id}" hx-swap="outerHTML"
style="view-transition-name:{transition_name}">
<div class="message-actions">{edit}{delete}{copy}{react}</div>
<div class="message-avatar">{picture}</div>
<div class="message-main"><div class="author"><strong>{author}</strong><time>{created}</time></div>
<div class="body">{body}</div>{attachments}<div class="reactions">{reactions}</div></div></article>"#,
        target_class = if target { "target" } else { "" },
        id = message.id,
        transition_name = if new_message {
            "message-new".into()
        } else {
            format!("message-{}", message.id)
        },
        edit = edit,
        delete = delete,
        copy = format_args!(
            r#"<button type="button" title="Copy link"
onclick="navigator.clipboard.writeText(location.origin+location.pathname+'?message={id}')">🔗</button>"#,
            id = message.id
        ),
        react = reaction_picker(message),
        picture = picture,
        author = format_args!(
            r#"<button class="username" type="button" data-name="{name}">{name}</button>"#,
            name = escape_html(&message.author_name)
        ),
        created = escape_html(&message.created_at),
        body = markdown_to_html(&message.content, custom_emojis, highlight, Some(&user.name),),
        attachments = attachments,
        reactions = reaction_html(message)
    )
}

fn older_sentinel(thread_id: i64, before: Option<i64>) -> String {
    before.map(|id| format!(
        r#"<div id="older-messages" hx-get="/threads/{thread_id}/messages?before={id}" hx-trigger="revealed" hx-swap="outerHTML"></div>"#
    )).unwrap_or_default()
}

fn quick_search() -> String {
    r##"<div class="quick-search-wrap"><form class="quick-search" action="/search" method="get" hx-get="/search/results"
hx-trigger="input changed delay:300ms, change changed delay:300ms" hx-target="#quick-results" hx-sync="closest form:replace">
<input name="q" placeholder="Quick search" autocomplete="off">
<input type="hidden" name="mode" value="regex"><input type="hidden" name="preset" value="30days">
</form><div id="quick-results" class="search-results"></div></div>"##
        .into()
}

pub fn render_chat(
    user: &User,
    thread: &Thread,
    threads: &[Thread],
    messages: &[Message],
    target: Option<i64>,
    emojis: &[Emoji],
    custom_emojis: &[Emoji],
) -> String {
    let emoji_catalog = serde_json::to_string(emojis).unwrap_or_else(|_| "[]".into());
    let composer_picture = user
        .picture
        .as_deref()
        .map(|p| {
            format!(
                r#"<img class="composer-picture" src="{}" alt="">"#,
                escape_html(&picture_url(p))
            )
        })
        .unwrap_or_default();
    let message_html = messages
        .iter()
        .map(|m| message_html(m, user, custom_emojis, target == Some(m.id)))
        .collect::<String>();
    let oldest = messages.first().map(|m| m.id);
    let target_script = target.map(|id| format!(
        r#"<script>requestAnimationFrame(()=>document.getElementById('message-{id}')?.scrollIntoView());</script>"#
    )).unwrap_or_else(|| r#"<script>requestAnimationFrame(()=>{const m=document.getElementById('messages');m.scrollTop=m.scrollHeight;});</script>"#.into());
    let composer_script = r#"<script>
const composer=document.querySelector('.composer textarea');
const fileInput=document.querySelector('.composer input[type=file]');
function resize(){composer.style.height='auto';composer.style.height=Math.min(composer.scrollHeight,160)+'px';}
composer.addEventListener('input',resize);
composer.addEventListener('keydown',e=>{if(e.key==='Enter'&&!e.shiftKey){e.preventDefault();composer.form.requestSubmit();}});
composer.addEventListener('dragover',e=>e.preventDefault());
composer.addEventListener('drop',e=>{
  e.preventDefault();
  fileInput.files=e.dataTransfer.files;
  fileInput.dispatchEvent(new Event('change',{bubbles:true}));
});
document.addEventListener('click',e=>{
  const name=e.target.closest('.username')?.dataset.name;
  if(!name)return;
  const start=composer.selectionStart,end=composer.selectionEnd;
  const mention='@'+name+' ';
  composer.setRangeText(mention,start,end,'end');
  composer.focus();
});
document.addEventListener('change',e=>{
  const input=e.target.closest('.composer input[type=file]');
  if(!input)return;
  const preview=document.querySelector('.attachment-preview');
  preview.replaceChildren();
  for(const file of input.files){
    if(!file.type.startsWith('image/'))continue;
    const image=document.createElement('img');
    image.src=URL.createObjectURL(file);image.alt=file.name;
    preview.append(image);
  }
});
</script>"#;
    shell(
        &thread.name,
        format!(
            r#"<main hx-ext="sse" sse-connect="/events?thread_id={id}">{header}<div class="layout"><aside class="sidebar"><h2>Threads</h2>
<div id="thread-list" sse-swap="thread-list" hx-swap="innerHTML">{thread_list}</div>
</aside><section class="chat"><h2>{name}</h2>
<div id="messages" sse-swap="message" hx-swap="beforeend transition:true">{messages}{older}</div>
<form class="composer" action="/threads/{id}/messages" method="post" enctype="multipart/form-data"
hx-post="/threads/{id}/messages" hx-swap="none" hx-on::after-request="this.reset(); resize()">
{composer_picture}
<textarea name="message" rows="1" maxlength="4096" placeholder="Write a message"></textarea>
<div class="attachment-preview"></div>
<div class="overlay"><label title="Attach file">＋<input type="file" name="files" multiple></label><button title="Send">Send</button></div>
</form></section></div><script id="emoji-catalog" type="application/json">{emoji_catalog}</script>{target_script}{composer_script}</main>"#,
            header = header(user),
            thread_list = render_thread_list(threads, thread.id),
            name = escape_html(&thread.name),
            id = thread.id,
            messages = message_html,
            older = older_sentinel(thread.id, oldest),
            target_script = target_script,
            composer_script = composer_script,
            emoji_catalog = emoji_catalog,
            composer_picture = composer_picture
        ),
    )
}

pub fn render_older(
    thread_id: i64,
    messages: &[Message],
    user: &User,
    custom_emojis: &[Emoji],
) -> String {
    let html = messages
        .iter()
        .map(|m| message_html(m, user, custom_emojis, false))
        .collect::<String>();
    format!(
        "{html}{}",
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
        .map(|p| {
            format!(
                r#"<img src="{}" alt="Profile picture">"#,
                escape_html(&picture_url(p))
            )
        })
        .unwrap_or_default();
    shell(
        "Settings",
        format!(
            r#"<main>{header}<section class="panel"><h2>Profile</h2>{error}{picture}<form action="/settings/profile" method="post" enctype="multipart/form-data"><input name="name" required maxlength="100" value="{name}"><input name="picture" type="file" accept="image/*"><button>Save profile</button></form>
<h2>Change password</h2><form action="/settings/password" method="post">
<label>Current password<input name="current_password" type="password" required></label>
<label>New password<input name="new_password" type="password" required minlength="8" maxlength="128"></label>
<label>Confirm new password<input name="password_confirm" type="password" required minlength="8" maxlength="128"></label>
<button>Change password</button></form></section></main>"#,
            header = header(user),
            name = escape_html(&user.name)
        ),
    )
}

pub fn render_users(user: &User, users: &[User]) -> String {
    let rows = users.iter().map(|u| {
        let avatar = u.picture.as_deref().map(|p| format!(r#"<img class="avatar" src="{}" alt="">"#, escape_html(&picture_url(p))))
            .unwrap_or_else(|| r#"<span class="avatar avatar-placeholder"></span>"#.into());
        let actions = if user.role == "admin" && u.id != user.id {
            let (role, label, icon) = match u.role.as_str() {
                "unverified" => ("standard", "Approve account", "✓"),
                "admin" => ("standard", "Make non-admin", "↓"),
                _ => ("admin", "Make admin", "↑"),
            };
            format!(r#"<div class="user-actions"><form action="/users/{id}/role" method="post"><input type="hidden" name="role" value="{role}"><button title="{label}" aria-label="{label}">{icon}</button></form><form action="/users/{id}/kick" method="post"><button title="Kick" aria-label="Kick">×</button></form></div>"#, id=u.id)
        } else { String::new() };
        format!(r#"<tr><td>{avatar}</td><td>{}</td><td>{}</td><td>{}</td><td>{actions}</td></tr>"#,
            escape_html(&u.name), escape_html(&u.email), escape_html(&u.role))
    }).collect::<String>();
    shell(
        "Users",
        format!(
            r#"<main>{header}<section class="panel"><h2>Users</h2><div class="users-table-wrap"><table class="users-table"><thead><tr><th></th><th>Name</th><th>Email</th><th>Role</th><th>Actions</th></tr></thead><tbody>{rows}</tbody></table></div></section></main>"#,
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
                r#"<article><img src="/uploads/reactions/{filename}" alt=":{name}:"><strong>: {name} :</strong>
<form action="/reactions/{id}/delete" method="post"><button>Delete</button></form></article>"#,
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
            r#"<main>{header}<section class="panel settings-panel"><h2>Upload custom emoji</h2>
<form action="/reactions" method="post" enctype="multipart/form-data"><input name="name" required maxlength="100" placeholder="Shortcode"><input name="file" type="file" accept="image/*" required><button>Upload</button></form>
<h2>Custom emoji</h2><div class="custom-emoji-grid">{custom_grid}</div><h2>Leaderboard (last 30 days)</h2><div class="leaderboard">{board}</div></section></main>"#,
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
            r#"<main>{header}<section class="panel"><h2>Edit message</h2><form action="/messages/{id}" method="post"
hx-post="/messages/{id}" hx-swap="none" hx-on::after-request="window.location.href='/threads/{thread_id}?message={id}'">
<textarea name="message" required maxlength="4096">{content}</textarea><button>Save</button></form></section></main>"#,
            header = header(user),
            id = message.id,
            thread_id = thread_id,
            content = escape_html(&message.content)
        ),
    )
}

pub fn render_edit_fragment(user: &User, message: &Message) -> String {
    format!(
        r#"<article class="message" id="message-{id}" style="view-transition-name:message-{id}">
<div class="author"><strong>{author}</strong></div>
<form action="/messages/{id}" method="post" hx-post="/messages/{id}" hx-swap="none">
<textarea name="message" required maxlength="4096">{content}</textarea>
<button>Save</button><button type="button"
onclick="window.location.reload()">Cancel</button></form></article>"#,
        id = message.id,
        author = escape_html(&user.name),
        content = escape_html(&message.content)
    )
}

pub fn render_search_results(
    results: &[SearchResult],
    query: &str,
    mode: &str,
    user: &User,
    custom_emojis: &[Emoji],
) -> String {
    results
        .iter()
        .map(|result| {
            let message = message_html_inner(
                &result.message,
                user,
                custom_emojis,
                false,
                Some((query, mode)),
                false,
            );
            format!(
                r#"<section class="search-result"><a href="/threads/{thread_id}?message={id}">{thread} · {time}</a>{message}</section>"#,
                thread_id = result.thread_id,
                id = result.id,
                thread = escape_html(&result.thread_name),
                time = escape_html(&result.message.created_at),
                message = message
            )
        })
        .collect()
}

pub fn render_search(context: &SearchRenderContext<'_>, results: &[SearchResult]) -> String {
    let SearchRenderContext {
        user,
        q,
        mode,
        preset,
        from,
        to,
        emojis,
        custom_emojis,
    } = context;
    let q = *q;
    let mode = *mode;
    let preset = *preset;
    let from = *from;
    let to = *to;
    let custom_dates = if preset == "custom" {
        r#"<div class="custom-dates"><input name="from" type="date" value="{from}"><input name="to" type="date" value="{to}"></div>"#
    } else {
        ""
    };
    let custom_dates = custom_dates
        .replace("{from}", &escape_html(from))
        .replace("{to}", &escape_html(to));
    let selected = |value: &str| if preset == value { " selected" } else { "" };
    let emoji_catalog = serde_json::to_string(emojis).unwrap_or_else(|_| "[]".into());
    shell(
        "Search",
        format!(
            r##"<main>{header}<section class="panel"><h2>Search messages</h2>
<form class="search-form" action="/search" method="get" hx-get="/search/results"
hx-trigger="input changed delay:300ms, change changed delay:300ms" hx-target="#search-results" hx-sync="closest form:replace">
<input name="q" value="{q}" placeholder="Search message bodies">
<select name="mode"><option value="regex"{regex}>Regex</option><option value="fulltext"{fulltext}>Full text</option></select>
<select name="preset" onchange="this.form.querySelector('.custom-dates')?.remove();this.value==='custom'&&this.form.insertAdjacentHTML('beforeend','<div class=custom-dates><input name=from type=date><input name=to type=date></div>')">
<option value="30days"{days}>Last 30 days</option><option value="today"{today}>Today</option><option value="week"{week}>This week</option><option value="month"{month}>This month</option><option value="year"{year}>This year</option><option value="all"{all}>All time</option><option value="custom"{custom_selected}>Custom</option></select>
{custom_dates}</form><div id="search-results" class="search-results">{results}</div>
<script id="emoji-catalog" type="application/json">{emoji_catalog}</script></section></main>"##,
            header = header(user),
            q = escape_html(q),
            regex = if mode == "regex" { " selected" } else { "" },
            fulltext = if mode == "fulltext" { " selected" } else { "" },
            days = selected("30days"),
            today = selected("today"),
            week = selected("week"),
            month = selected("month"),
            year = selected("year"),
            all = selected("all"),
            custom_selected = selected("custom"),
            custom_dates = custom_dates,
            results = render_search_results(results, q, mode, user, custom_emojis),
            emoji_catalog = emoji_catalog
        ),
    )
}

pub struct SearchRenderContext<'a> {
    pub user: &'a User,
    pub q: &'a str,
    pub mode: &'a str,
    pub preset: &'a str,
    pub from: &'a str,
    pub to: &'a str,
    pub emojis: &'a [Emoji],
    pub custom_emojis: &'a [Emoji],
}
