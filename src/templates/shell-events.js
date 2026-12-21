const activeEventSources=new Set();
let messageScrollTop=0;
let messageNearBottom=true;
let olderScrollHeight=0;
let olderScrollTop=0;
let preservedAnchor=null;
let preservedAnchorOffset=0;

function currentLayout(){
  return document.getElementById('layout');
}

function applyTheme(theme){
  document.documentElement.dataset.theme=theme;
  document.documentElement.style.colorScheme=theme;
  const button=document.querySelector('.theme-toggle');
  if(button){
    button.textContent=theme==='dark'?'☀':'☾';
    button.setAttribute('aria-label',`Switch to ${theme==='dark'?'light':'dark'} theme`);
  }
}

function initializeTheme(){
  const saved=localStorage.getItem('cheep:theme');
  applyTheme(saved==='dark'||saved==='light'?saved:'light');
  document.querySelector('.theme-toggle')?.addEventListener('click',()=>{
    const theme=document.documentElement.dataset.theme==='dark'?'light':'dark';
    localStorage.setItem('cheep:theme',theme);
    applyTheme(theme);
  });
}

function initializeSearchFilters(){
  document.querySelectorAll('.search-filter').forEach(filter=>{
    const items=[...filter.querySelectorAll('input[data-filter]')];
    const type=filter.dataset.filterType;
    const form=filter.closest('form');
    const hidden=form?.querySelector(`input[type=hidden][name="${type}"]`);
    const selectAll=filter.querySelector('[data-select-all]');
    const search=filter.querySelector('.search-filter-search');
    const summary=filter.querySelector('summary');
    if(!form||!hidden||!selectAll||!search||!summary)return;
    const update=(notify=true)=>{
      const checked=items.filter(item=>item.checked);
      selectAll.checked=hidden.value==='*'&&items.length===0||items.length>0&&checked.length===items.length;
      selectAll.indeterminate=checked.length>0&&checked.length<items.length;
      hidden.value=selectAll.checked?'*':checked.map(item=>item.value).join(',');
      const label=type==='thread'?'threads':'authors';
      summary.textContent=selectAll.checked?`All ${label}`:checked.length===0?`No ${label}`:
        checked.length<=2?checked.map(item=>item.closest('label').querySelector('span').childNodes[0].textContent.trim()).join(', '):
        `${checked.length} ${label}`;
      if(notify)htmx.trigger(form,'searchfilterchange');
    };
    update(false);
    items.forEach(input=>input.addEventListener('change',event=>{
      event.stopPropagation();
      update();
    }));
    selectAll.addEventListener('change',event=>{
      event.stopPropagation();
      items.forEach(input=>input.checked=selectAll.checked);
      update();
    });
    search.addEventListener('input',event=>{
      event.stopPropagation();
      const term=search.value.toLocaleLowerCase();
      items.forEach(input=>{
        input.closest('label').hidden=!input.closest('label').textContent.toLocaleLowerCase().includes(term);
      });
    });
  });
  document.querySelectorAll('.search-sort').forEach(button=>{
    const form=button.closest('form');
    const updateSort=()=>{
      const sort=form.querySelector('input[name=sort]').value;
      const dir=form.querySelector('input[name=dir]').value;
      form.querySelectorAll('.search-sort').forEach(candidate=>{
        const active=candidate.dataset.sort===sort;
        candidate.querySelector('span').textContent=active?(dir==='asc'?'▲':'▼'):'';
        if(active)candidate.closest('th').setAttribute('aria-sort',dir==='asc'?'ascending':'descending');
        else candidate.closest('th').removeAttribute('aria-sort');
      });
    };
    updateSort();
    button.addEventListener('click',()=>{
      const sort=form.querySelector('input[name=sort]');
      const dir=form.querySelector('input[name=dir]');
      if(sort.value===button.dataset.sort)dir.value=dir.value==='asc'?'desc':'asc';
      else{sort.value=button.dataset.sort;dir.value='asc';}
      updateSort();
      htmx.trigger(form,'searchfilterchange');
    });
  });
  const form=document.getElementById('search-controls');
  const preset=form?.querySelector('select[name=preset]');
  const from=form?.querySelector('input[name=from]');
  const to=form?.querySelector('input[name=to]');
  const updateDates=()=>{
    const custom=preset.value==='custom';
    form.querySelector('.search-date-controls').hidden=!custom;
    from.disabled=!custom;
    to.disabled=!custom;
    from.max=to.value;
    to.min=from.value;
  };
  if(preset)updateDates();
  preset?.addEventListener('change',()=>{
    updateDates();
  });
  from?.addEventListener('input',updateDates);
  to?.addEventListener('input',updateDates);
  document.querySelectorAll('.quick-search').forEach(quick=>{
    quick.querySelector('input[name=q]').addEventListener('input',event=>{
      if(!event.target.value.trim()){
        htmx.trigger(quick,'htmx:abort');
        document.getElementById('quick-results').replaceChildren();
      }
    });
  });
}

function initializeInvite(){
  const output=document.querySelector('.invite-output');
  if(!output)return;
  const code=output.dataset.inviteCode;
  const url=new URL(`/invite/${encodeURIComponent(code)}`,location.href).href;
  output.querySelector('.invite-url').value=url;
  const origin=new URL('/',location.href).origin;
  output.querySelector('.invite-qr').src=
    `/invites/${encodeURIComponent(code)}/qr?base=${encodeURIComponent(origin)}`;
  output.querySelector('.copy-invite').addEventListener('click',async()=>{
    try{
      await navigator.clipboard.writeText(url);
      showToast('invite link copied to clipboard');
    }catch(error){
      console.error('Could not copy invite link',error);
      showToast('could not copy invite link');
    }
  });
}

function updateJumpToLatest(layout=currentLayout()){
  const pane=layout?.querySelector('#messages');
  const button=layout?.querySelector('.jump-to-latest');
  if(!pane||!button)return;
  button.hidden=layout.dataset.atLatest==='true'&&pane.scrollHeight-pane.scrollTop-pane.clientHeight<36;
}

function scrollStorageKey(layout){
  return `cheep:thread:${layout.dataset.threadId}:message`;
}

function lastVisibleMessage(pane){
  const bounds=pane.getBoundingClientRect();
  const visible=[...pane.querySelectorAll('.message')].filter(message=>{
    const rect=message.getBoundingClientRect();
    return rect.bottom>bounds.top&&rect.top<bounds.bottom;
  });
  return visible.at(-1)?.id||null;
}

function firstVisibleMessage(pane){
  const bounds=pane.getBoundingClientRect();
  for(const message of pane.querySelectorAll('.message')){
    const rect=message.getBoundingClientRect();
    if(rect.bottom>bounds.top)return {id:message.id,offset:rect.top-bounds.top};
  }
  return null;
}

function preserveMessageViewport(){
  const pane=document.getElementById('messages');
  if(!pane)return;
  preservedAnchor=firstVisibleMessage(pane);
  preservedAnchorOffset=preservedAnchor?.offset??0;
  messageScrollTop=pane.scrollTop;
}

function showToast(message){
  let region=document.querySelector('.toast-region');
  if(!region){
    region=document.createElement('div');
    region.className='toast-region';
    region.setAttribute('aria-live','polite');
    document.body.append(region);
  }
  const toast=document.createElement('div');
  toast.className='toast';
  toast.textContent=message;
  region.replaceChildren(toast);
  requestAnimationFrame(()=>toast.classList.add('visible'));
  setTimeout(()=>toast.remove(),2200);
}

function showUndoBanner(pending){
  const remaining=Math.max(0,Math.ceil((pending.expiresAt-Date.now())/1000));
  if(!remaining)return;
  let banner=document.querySelector('.undo-banner');
  if(!banner){
    banner=document.createElement('div');
    banner.className='undo-banner';
    banner.innerHTML='<span></span><button type="button">Undo</button><span class="undo-seconds"></span>';
    document.body.append(banner);
  }
  banner.querySelector('span').textContent=`${pending.label} hidden`;
  const update=()=>{
    const seconds=Math.max(0,Math.ceil((pending.expiresAt-Date.now())/1000));
    banner.querySelector('.undo-seconds').textContent=`${seconds}s`;
    if(!seconds){banner.remove();sessionStorage.removeItem('cheep:undo');}
  };
  update();
  const timer=setInterval(update,1000);
  banner.querySelector('button').onclick=async()=>{
    const response=await fetch(`/undo/${pending.kind}/${pending.id}`,{method:'POST'});
    if(response.ok){
      clearInterval(timer);
      sessionStorage.removeItem('cheep:undo');
      location.reload();
    }
  };
}

document.addEventListener('submit',event=>{
  const form=event.target;
  const action=new URL(form.action,location.href).pathname;
  let pending=null;
  let match=action.match(/^\/messages\/(\d+)\/delete$/);
  if(match)pending={kind:'message',id:match[1],label:'Message'};
  match=action.match(/^\/users\/(\d+)\/kick$/);
  if(match)pending={kind:'user',id:match[1],label:'User'};
  match=action.match(/^\/threads\/(\d+)\/archive$/);
  if(match&&form.querySelector('button')?.getAttribute('title')==='Archive thread')pending={kind:'thread',id:match[1],label:'Thread'};
  if(pending){
    pending.expiresAt=Date.now()+30000;
    sessionStorage.setItem('cheep:undo',JSON.stringify(pending));
  }
});

function scrollTargetIntoView(layout){
  const targetId=layout?.dataset.targetMessage;
  const target=targetId?document.getElementById(`message-${targetId}`):null;
  if(!target)return false;
  target.scrollIntoView({block:'center',behavior:'instant'});
  target.classList.add('search-target');
  return true;
}

function initializeChat(layout){
  if(!layout)return;
  document.title=`${layout.dataset.threadName} · cheep`;
  if(layout.dataset.chatInitialized)return;
  layout.dataset.chatInitialized='true';
  const pane=layout.querySelector('#messages');
  if(!pane)return;
  const restore=()=>{
    if(scrollTargetIntoView(layout))return;
    if(layout.dataset.atLatest==='true'){
      pane.scrollTop=pane.scrollHeight;
      return;
    }
    const saved=localStorage.getItem(scrollStorageKey(layout));
    const anchor=saved?document.getElementById(saved):null;
    if(anchor){
      anchor.scrollIntoView({block:'end'});
    }else{
      pane.scrollTop=pane.scrollHeight;
    }
  };
  requestAnimationFrame(()=>requestAnimationFrame(restore));
  if(layout.dataset.targetMessage){
    setTimeout(()=>delete layout.dataset.targetMessage,1200);
  }
  layout.querySelectorAll('#messages img').forEach(image=>{
    if(!image.complete)image.addEventListener('load',()=>scrollTargetIntoView(layout),{once:true});
  });
  let saveTimer;
  pane.addEventListener('scroll',()=>{
    updateJumpToLatest(layout);
    clearTimeout(saveTimer);
    saveTimer=setTimeout(()=>{
      const message=lastVisibleMessage(pane);
      if(message)localStorage.setItem(scrollStorageKey(layout),message);
    },100);
  },{passive:true});
  layout.querySelector('.mobile-thread-back')?.addEventListener('click',()=>{
    layout.classList.add('mobile-show-threads');
  });
  layout.querySelector('.mobile-thread-close')?.addEventListener('click',()=>{
    layout.classList.remove('mobile-show-threads');
    layout.classList.add('mobile-entering-thread');
    setTimeout(()=>layout.classList.remove('mobile-entering-thread'),180);
  });
  layout.classList.add('mobile-entering-thread');
  setTimeout(()=>layout.classList.remove('mobile-entering-thread'),180);
  updateJumpToLatest(layout);
  initializeArchived(layout);
}

function initializeArchived(root){
  const archived=root?.querySelector('.archived-section');
  if(archived&&!archived.dataset.initialized){
    archived.dataset.initialized='true';
    archived.open=localStorage.getItem('cheep:archived-open')==='true';
    archived.addEventListener('toggle',()=>{
      localStorage.setItem('cheep:archived-open',String(archived.open));
    });
  }
}

document.addEventListener('htmx:sseOpen',event=>{
  if(event.detail?.source)activeEventSources.add(event.detail.source);
});
document.addEventListener('htmx:sseMessage',event=>{
  if(event.detail?.type!=='thread-activity')return;
  const {threadId,authorId,unread,unreadCount,muted,tagged}=JSON.parse(event.detail.data);
  const layout=currentLayout();
  if(!layout||authorId===Number(layout.dataset.userId)||threadId===Number(layout.dataset.threadId))return;
  const row=layout.querySelector(`[data-thread-id="${threadId}"]`);
  if(!row)return;
  row.classList.toggle('unread',unread);
  let pip=row.querySelector('.tag-pip');
  if(tagged&&!pip){
    pip=document.createElement('span');
    pip.className='tag-pip';
    pip.title='Tagged';
    row.querySelector('a').prepend(pip);
  }else if(!tagged&&pip)pip.remove();
  let badge=row.querySelector('.unread-badge');
  if(unread&&!muted&&unreadCount>0&&!badge){
    badge=document.createElement('span');
    badge.className='unread-badge';
    row.querySelector('a').append(badge);
  }
  if(badge){
    if(!unread||muted||!unreadCount)badge.remove();
    else{
      badge.textContent=String(unreadCount);
      badge.setAttribute('aria-label',`${unreadCount} unread messages`);
    }
  }
});
document.addEventListener('htmx:sseClose',event=>{
  if(event.detail?.source)activeEventSources.delete(event.detail.source);
});
document.addEventListener('htmx:beforeSwap',event=>{
  const target=event.detail?.target||event.target;
  if(target?.id==='quick-results'&&event.detail.requestConfig?.parameters?.q!==document.querySelector('.quick-search input[name=q]')?.value){
    event.detail.shouldSwap=false;
  }
  const pane=document.getElementById('messages');
  if(target?.id==='layout'){
    for(const source of activeEventSources)source.close();
    activeEventSources.clear();
  }
  if(pane&&target?.id==='messages'){
    messageScrollTop=pane.scrollTop;
    messageNearBottom=pane.scrollHeight-pane.scrollTop-pane.clientHeight<48;
  }else if(pane&&target?.id==='older-messages'){
    olderScrollHeight=pane.scrollHeight;
    olderScrollTop=pane.scrollTop;
  }else if(target?.closest?.('.message')&&pane){
    preserveMessageViewport();
  }
});
document.addEventListener('htmx:afterSwap',event=>{
  const target=event.detail?.target||event.target;
  const pane=document.getElementById('messages');
  if(target?.id==='layout'){
    initComposer(currentLayout());
    initializeChat(currentLayout());
  }else if(target?.id==='thread-list'){
    initializeArchived(target);
  }else if(pane&&target?.id==='messages'){
    const ownMessage=target.lastElementChild?.matches?.('.message')&&Number(target.lastElementChild.dataset.authorId)===Number(currentLayout()?.dataset.userId);
    if(ownMessage||messageNearBottom){
      pane.scrollTop=pane.scrollHeight;
      if(!pane.querySelector('#newer-messages'))currentLayout().dataset.atLatest='true';
    }else{
      pane.scrollTop=messageScrollTop;
    }
  }else if(pane&&target?.id==='older-messages'){
    pane.scrollTop=olderScrollTop+pane.scrollHeight-olderScrollHeight;
  }else if(pane&&target?.id==='newer-messages'){
    if(!pane.querySelector('#newer-messages')){
      currentLayout().dataset.atLatest='true';
    }
  }else if(target?.closest?.('.message')&&pane){
    const anchor=preservedAnchor?document.getElementById(preservedAnchor.id):null;
    if(anchor){
      const nextOffset=anchor.getBoundingClientRect().top-pane.getBoundingClientRect().top;
      pane.scrollTop+=nextOffset-preservedAnchorOffset;
    }else{
      pane.scrollTop=messageScrollTop;
    }
    preservedAnchor=null;
  }
  if(pane)decorateMentions(pane);
  updateJumpToLatest(currentLayout());
  target?.querySelectorAll?.('.reaction').forEach(reaction=>{
    reaction.classList.remove('bump');
    void reaction.offsetWidth;
    reaction.classList.add('bump');
  });
});
document.addEventListener('htmx:afterSettle',()=>{
  const layout=currentLayout();
  initComposer(layout);
  initializeChat(layout);
  initializeArchived(layout);
  if(typeof decorateMentions==='function')decorateMentions(layout);
});
document.addEventListener('click',async event=>{
  const button=event.target.closest('.copy-link');
  if(!button)return;
  const url=new URL(location.href);
  url.search='';
  url.searchParams.set('message',button.dataset.messageId);
  try{
    await navigator.clipboard.writeText(url.href);
    showToast('link copied to clipboard');
  }catch(error){
    console.error('Could not copy message link',error);
    showToast('could not copy link');
  }
});
window.addEventListener('beforeunload',()=>{
  for(const source of activeEventSources)source.close();
  activeEventSources.clear();
});
initComposer(currentLayout());
initializeChat(currentLayout());
if(typeof decorateMentions==='function')decorateMentions(currentLayout());
initializeTheme();
initializeSearchFilters();
initializeInvite();
try{
  const pending=JSON.parse(sessionStorage.getItem('cheep:undo')||'null');
  if(pending)showUndoBanner(pending);
}catch(error){
  sessionStorage.removeItem('cheep:undo');
}
