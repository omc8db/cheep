const activeEventSources=new Set();
let messageScrollTop=0;
let messageNearBottom=true;
let preservedAnchor=null;
let preservedAnchorOffset=0;
const historyScrollStates=new WeakMap();
let mentionDecorationScheduled=false;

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
  document.querySelectorAll('.theme-toggle-menu').forEach(menuButton=>{
    menuButton.textContent=`Switch to ${theme==='dark'?'light':'dark'} theme`;
  });
}

function initializeTheme(){
  const saved=localStorage.getItem('cheep:theme');
  applyTheme(saved==='dark'||saved==='light'?saved:'light');
  document.addEventListener('click',event=>{
    if(!event.target.closest('.theme-toggle,.theme-toggle-menu'))return;
    const theme=document.documentElement.dataset.theme==='dark'?'light':'dark';
    localStorage.setItem('cheep:theme',theme);
    applyTheme(theme);
  });
}

function initializeLocalTimes(root=document){
  root.querySelectorAll('time').forEach(time=>{
    const raw=time.getAttribute('datetime')||time.textContent.trim();
    const normalized=/^\d{4}-\d{2}-\d{2}[\s]\d/.test(raw)?raw.replace(' ','T')+'Z':raw;
    const date=new Date(normalized);
    if(Number.isNaN(date.valueOf()))return;
    time.dateTime=date.toISOString();
    time.textContent=date.toLocaleString([],{
      year:'numeric',month:'short',day:'numeric',hour:'numeric',minute:'2-digit'
    });
    time.title=date.toLocaleString();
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
    if(await copyText(url)){
      showToast('invite link copied to clipboard');
    }else{
      window.prompt('Copy this invite link:',url);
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

function scheduleMentionDecoration(){
  if(mentionDecorationScheduled)return;
  mentionDecorationScheduled=true;
  requestAnimationFrame(()=>{
    mentionDecorationScheduled=false;
    if(typeof decorateMentions==='function')decorateMentions(currentLayout());
  });
}

function initializeHistoryScroll(pane){
  const state={touching:false,lastScroll:0,timer:null,pending:null};
  historyScrollStates.set(pane,state);
  const activity=()=>{
    state.lastScroll=performance.now();
    scheduleOlderSwap(pane,state);
  };
  pane.addEventListener('touchstart',()=>{
    state.touching=true;
    clearTimeout(state.timer);
  },{passive:true});
  const endTouch=event=>{
    state.touching=event.touches?.length>0;
    activity();
  };
  pane.addEventListener('touchend',endTouch,{passive:true});
  pane.addEventListener('touchcancel',endTouch,{passive:true});
  pane.addEventListener('scroll',activity,{passive:true});
}

function scheduleOlderSwap(pane,state){
  clearTimeout(state.timer);
  if(!state.pending||state.touching)return;
  const delay=Math.max(0,50-(performance.now()-state.lastScroll));
  state.timer=setTimeout(()=>{
    if(!state.pending||state.touching)return;
    const {target,html}=state.pending;
    state.pending=null;
    if(!pane.isConnected||!target.isConnected)return;
    const anchor=firstVisibleMessage(pane);
    const scrollTop=pane.scrollTop;
    const scrollHeight=pane.scrollHeight;
    htmx.swap(target,html,{swapStyle:'outerHTML',settleDelay:20},{eventInfo:{target}});
    const element=anchor?document.getElementById(anchor.id):null;
    if(element&&pane.contains(element)){
      const offset=element.getBoundingClientRect().top-pane.getBoundingClientRect().top;
      pane.scrollTop=Math.max(0,pane.scrollTop+offset-anchor.offset);
    }else{
      pane.scrollTop=Math.max(0,scrollTop+pane.scrollHeight-scrollHeight);
    }
    updateJumpToLatest();
  },delay);
}

async function queueOlderSwap(pane,target,html){
  const state=historyScrollStates.get(pane);
  if(!state)throw new Error('History scrolling was not initialized');
  const fragment=new DOMParser().parseFromString(html,'text/html');
  const images=[...fragment.querySelectorAll('.attachment img,.body img')];
  if(images.length){
    const loading=images.map(element=>{
      const image=new Image();
      image.src=element.src;
      return image.decode().catch(error=>console.warn('Could not preload history image',error));
    });
    await Promise.race([Promise.all(loading),new Promise(resolve=>setTimeout(resolve,2500))]);
  }
  if(!pane.isConnected||!target.isConnected)return;
  state.pending={target,html};
  scheduleOlderSwap(pane,state);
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

async function copyText(text){
  if(navigator.clipboard?.writeText){
    try{
      await navigator.clipboard.writeText(text);
      return true;
    }catch(error){
      console.warn('Clipboard access failed; trying the copy fallback',error);
    }
  }
  const field=document.createElement('textarea');
  field.value=text;
  field.readOnly=true;
  field.style.position='fixed';
  field.style.left='-9999px';
  document.body.append(field);
  field.select();
  field.setSelectionRange(0,field.value.length);
  let copied=false;
  try{
    copied=document.execCommand('copy');
  }catch(error){
    console.warn('Copy fallback failed',error);
  }finally{
    field.remove();
  }
  return copied;
}

function showUndoBanner(pending){
  const remaining=Math.max(0,Math.ceil((pending.expiresAt-Date.now())/1000));
  if(!remaining)return;
  let banner=document.querySelector('.undo-banner');
  if(!banner){
    banner=document.createElement('div');
    banner.className='undo-banner';
    banner.innerHTML='<span></span><button type="button" class="undo-action">Undo</button><span class="undo-seconds"></span><button type="button" class="undo-dismiss" aria-label="Dismiss undo banner">×</button>';
    document.body.append(banner);
  }
  banner.querySelector('span').textContent=`${pending.label} hidden`;
  const update=()=>{
    const seconds=Math.max(0,Math.ceil((pending.expiresAt-Date.now())/1000));
    banner.querySelector('.undo-seconds').textContent=`${seconds}s`;
    if(!seconds)dismiss();
  };
  const timer=setInterval(update,1000);
  const dismiss=()=>{
    clearInterval(timer);
    banner.remove();
    sessionStorage.removeItem('cheep:undo');
  };
  update();
  banner.querySelector('.undo-dismiss').onclick=dismiss;
  banner.querySelector('.undo-action').onclick=async()=>{
    const response=await fetch(`/undo/${pending.kind}/${pending.id}`,{method:'POST'});
    if(response.ok){
      dismiss();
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
  initializeHistoryScroll(pane);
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
  restore();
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
    layout.querySelector('.mobile-thread-pip')?.classList.remove('activity','mention');
  });
  layout.querySelector('.mobile-thread-close')?.addEventListener('click',()=>{
    layout.classList.remove('mobile-show-threads');
  });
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
  const {threadId,authorId,unread,unreadCount,muted,notificationPreference,tagged}=JSON.parse(event.detail.data);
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
  if(!muted&&notificationPreference!==1&&unread){
    const indicator=layout.querySelector('.mobile-thread-pip');
    indicator?.classList.add('activity');
    indicator?.classList.toggle('mention',tagged);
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
    event.detail.shouldSwap=false;
    queueOlderSwap(pane,target,event.detail.serverResponse).catch(error=>{
      console.error('Could not display older messages',error);
      showToast('Could not display older messages. Reload to try again.');
    });
  }else if(target?.closest?.('.message')&&pane){
    preserveMessageViewport();
  }
});
document.addEventListener('htmx:afterSwap',event=>{
  const target=event.detail?.target||event.target;
  initializeLocalTimes(target);
  const pane=document.getElementById('messages');
  if(target?.id==='older-messages'){
    scheduleMentionDecoration();
    return;
  }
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
  if(pane)scheduleMentionDecoration();
  updateJumpToLatest(currentLayout());
  target?.querySelectorAll?.('.reaction').forEach(reaction=>{
    reaction.classList.remove('bump');
    void reaction.offsetWidth;
    reaction.classList.add('bump');
  });
});
document.addEventListener('htmx:afterSettle',event=>{
  if(event.detail?.target?.id==='older-messages'){
    scheduleMentionDecoration();
    return;
  }
  const layout=currentLayout();
  initComposer(layout);
  initializeChat(layout);
  initializeArchived(layout);
  scheduleMentionDecoration();
});
document.addEventListener('click',async event=>{
  const button=event.target.closest('.copy-link');
  if(!button)return;
  const url=new URL(location.href);
  url.search='';
  url.searchParams.set('message',button.dataset.messageId);
  const status=button.closest('.message-details')?.querySelector('.message-details-status');
  if(await copyText(url.href)){
    if(status)status.textContent='Link copied to clipboard.';
    else showToast('link copied to clipboard');
  }else if(status){
    const field=document.createElement('input');
    field.type='text';
    field.readOnly=true;
    field.value=url.href;
    field.setAttribute('aria-label','Message link to copy');
    status.replaceChildren(document.createTextNode('Copy this link: '),field);
    field.focus();
    field.select();
    field.setSelectionRange(0,field.value.length);
  }else{
    window.prompt('Copy this message link:',url.href);
  }
});
window.addEventListener('beforeunload',()=>{
  for(const source of activeEventSources)source.close();
  activeEventSources.clear();
});
document.addEventListener('click',event=>{
  const search=event.target.closest('.mobile-search-toggle,.chat-mobile-search-toggle');
  const rewind=event.target.closest('.rewind-toggle');
  if(!event.target.closest('.header-search,.chat-mobile-search-toggle')){
    document.querySelector('.header-search')?.classList.remove('mobile-search-open');
    document.querySelectorAll('.mobile-search-toggle,.chat-mobile-search-toggle').forEach(button=>{
      button.setAttribute('aria-expanded','false');
    });
  }
  if(!event.target.closest('.rewind-form')){
    document.querySelectorAll('.rewind-form.open').forEach(form=>{
      form.classList.remove('open');
      form.querySelector('.rewind-toggle')?.setAttribute('aria-expanded','false');
    });
  }
  if(search){
    const header=document.querySelector('.header-search');
    const open=header.classList.toggle('mobile-search-open');
    search.setAttribute('aria-expanded',String(open));
    document.querySelectorAll('.mobile-search-toggle,.chat-mobile-search-toggle').forEach(button=>{
      button.setAttribute('aria-expanded',String(open));
    });
    if(open)header.querySelector('.quick-search input')?.focus();
  }
  if(rewind){
    const form=rewind.closest('.rewind-form');
    const open=form.classList.toggle('open');
    rewind.setAttribute('aria-expanded',String(open));
    if(open)form.querySelector('input[type=date]')?.focus();
  }
});
let messageDetails;
let detailMessageId;
let detailReactionId;
let pendingDetailReactionId;
let detailRemoval;

function showMessageDetailsCatalogError(picker,error){
  console.error('Could not load emoji catalog',error);
  if(!picker.isConnected)return;
  const status=picker.querySelector('.reaction-status');
  status.textContent='Could not load reactions. ';
  const retry=document.createElement('button');
  retry.type='button';
  retry.textContent='Retry';
  retry.addEventListener('click',()=>loadMessageDetailsChoices(picker));
  status.append(retry);
}

function loadMessageDetailsChoices(picker){
  picker.querySelector('.reaction-status').textContent='Loading reactions…';
  loadEmojiCatalog().then(catalog=>{
    if(!picker.isConnected)return;
    picker.querySelector('.reaction-status').textContent='';
    renderReactionChoices(picker,catalog,picker.querySelector('input').value);
  }).catch(error=>showMessageDetailsCatalogError(picker,error));
}

function messageDetailsReactionAdded(picker,id){
  if(!messageDetails?.open||!picker.isConnected)return;
  pendingDetailReactionId=String(id);
  const message=document.getElementById(detailMessageId);
  if(message?.querySelector(`.reaction[data-emoji-id="${pendingDetailReactionId}"]`)){
    renderMessageDetails(message);
  }else{
    picker.querySelector('.reaction-status').textContent='Reaction added. Updating…';
  }
}

function renderMessageDetails(message){
  const content=messageDetails.querySelector('.message-details-message');
  const avatar=message.querySelector('.message-avatar').cloneNode(true);
  const main=document.createElement('div');
  main.className='message-main';
  const author=message.querySelector('.author').cloneNode(true);
  const username=author.querySelector('.username');
  if(username)username.replaceWith(document.createTextNode(username.textContent));
  const body=message.querySelector('.body').cloneNode(true);
  body.querySelectorAll('[popover]').forEach(popup=>popup.remove());
  main.append(author,body);
  message.querySelectorAll('.message-main > .attachment').forEach(attachment=>main.append(attachment.cloneNode(true)));
  content.replaceChildren(avatar,main);

  const actions=messageDetails.querySelector('.message-details-actions');
  actions.replaceChildren();
  const layout=currentLayout();
  const messageId=message.id.replace(/^message-/,'');
  const own=message.dataset.authorId===layout.dataset.userId;
  if(own){
    const edit=document.createElement('a');
    edit.href=`/messages/${messageId}/edit`;
    edit.setAttribute('hx-get',edit.getAttribute('href'));
    edit.setAttribute('hx-target',`#${message.id}`);
    edit.setAttribute('hx-swap','outerHTML');
    edit.setAttribute('aria-label','Edit message');
    edit.textContent='Edit';
    actions.append(edit);
  }
  if(own||layout.dataset.userAdmin==='true'){
    const form=document.createElement('form');
    form.action=`/messages/${messageId}/delete`;
    form.method='post';
    const button=document.createElement('button');
    button.type='submit';
    button.title='Delete message';
    button.setAttribute('aria-label','Delete message');
    button.textContent='Delete';
    form.append(button);
    actions.append(form);
  }
  const copy=document.createElement('button');
  copy.type='button';
  copy.className='copy-link';
  copy.dataset.messageId=messageId;
  copy.setAttribute('aria-label','Copy message link');
  copy.textContent='Copy link';
  actions.append(copy);
  htmx.process(actions);

  const tabs=messageDetails.querySelector('.message-details-tabs');
  const reactors=messageDetails.querySelector('.message-details-reactors');
  const reactions=[...message.querySelectorAll('.reactions > .reaction')];
  if(pendingDetailReactionId&&reactions.some(reaction=>reaction.dataset.emojiId===pendingDetailReactionId)){
    detailReactionId=pendingDetailReactionId;
    pendingDetailReactionId=undefined;
  }
  if(detailReactionId!=='add'&&!reactions.some(reaction=>reaction.dataset.emojiId===detailReactionId)){
    detailReactionId=reactions[0]?.dataset.emojiId||'add';
  }
  tabs.replaceChildren();
  if(detailReactionId!=='add')reactors.replaceChildren();
  for(const reaction of reactions){
    const popup=reaction.querySelector('.reactor-popup');
    const name=popup.querySelector('.reactor-reaction strong').textContent;
    const selected=reaction.dataset.emojiId===detailReactionId;
    const tab=document.createElement('button');
    tab.type='button';
    tab.setAttribute('role','tab');
    tab.setAttribute('aria-selected',String(selected));
    tab.setAttribute('aria-controls','message-details-reactors');
    tab.setAttribute('aria-label',`${name} ${popup.querySelectorAll('.reactor').length}`);
    tab.id=`message-details-tab-${reaction.dataset.emojiId}`;
    tab.tabIndex=selected?0:-1;
    tab.dataset.emojiId=reaction.dataset.emojiId;
    tab.append(popup.querySelector('.reactor-reaction-icon').cloneNode(true));
    tab.append(document.createTextNode(` ${popup.querySelectorAll('.reactor').length}`));
    tabs.append(tab);
    if(selected){
      popup.querySelectorAll('.reactor').forEach(reactor=>{
        const row=reactor.cloneNode(true);
        if(reactor.dataset.userId===currentLayout()?.dataset.userId){
          const remove=document.createElement('button');
          remove.type='button';
          remove.className='message-details-remove-reaction';
          remove.dataset.emojiId=reaction.dataset.emojiId;
          remove.setAttribute('aria-label',`Remove your ${name} reaction`);
          remove.title=`Remove your ${name} reaction`;
          remove.textContent='×';
          remove.disabled=detailRemoval?.messageId===detailMessageId&&detailRemoval.emojiId===reaction.dataset.emojiId;
          row.append(remove);
        }
        reactors.append(row);
      });
      reactors.setAttribute('aria-labelledby',tab.id);
    }
  }
  const add=document.createElement('button');
  add.type='button';
  add.id='message-details-tab-add';
  add.dataset.emojiId='add';
  add.setAttribute('role','tab');
  add.setAttribute('aria-selected',String(detailReactionId==='add'));
  add.setAttribute('aria-controls','message-details-reactors');
  add.setAttribute('aria-label','Add reaction');
  add.tabIndex=detailReactionId==='add'?0:-1;
  add.textContent='+';
  tabs.append(add);
  if(detailReactionId==='add'){
    reactors.setAttribute('aria-labelledby',add.id);
    if(!reactors.querySelector('.message-details-picker')){
      const picker=document.createElement('div');
      picker.className='message-details-picker';
      picker.dataset.messageId=message.id.replace(/^message-/,'');
      picker.innerHTML='<input type="search" placeholder="Find a reaction" aria-label="Find a reaction" autocomplete="off"><div class="reaction-status" role="status"></div><div class="reaction-options"></div>';
      reactors.replaceChildren(picker);
      loadMessageDetailsChoices(picker);
    }else{
      updateMessageDetailsChoices(reactors.querySelector('.message-details-picker'));
    }
  }
}

function openMessageDetails(message){
  if(!messageDetails){
    messageDetails=document.createElement('dialog');
    messageDetails.className='message-details';
    messageDetails.setAttribute('aria-label','Message details');
    messageDetails.innerHTML='<div class="message-details-header"><h2>Message details</h2><button type="button" class="message-details-close">Close</button></div><div class="message-details-message"></div><div class="message-details-actions"></div><div class="message-details-tabs" role="tablist" aria-label="Reactions"></div><div class="message-details-status" role="status"></div><div id="message-details-reactors" class="message-details-reactors" role="tabpanel"></div>';
    document.body.append(messageDetails);
    messageDetails.querySelector('.message-details-close').addEventListener('click',()=>messageDetails.close());
    messageDetails.querySelector('.message-details-actions').addEventListener('click',event=>{
      if(event.target.closest('a[hx-get]'))messageDetails.close();
    });
    messageDetails.querySelector('.message-details-reactors').addEventListener('click',async event=>{
      const button=event.target.closest('.message-details-remove-reaction');
      if(!button||detailRemoval)return;
      const operation={messageId:detailMessageId,emojiId:button.dataset.emojiId};
      detailRemoval=operation;
      button.disabled=true;
      const status=messageDetails.querySelector('.message-details-status');
      status.textContent='Removing reaction…';
      try{
        const messageId=operation.messageId.replace(/^message-/,'');
        const response=await fetch(`/messages/${messageId}/reactions/${operation.emojiId}`,{
          method:'DELETE',redirect:'error'
        });
        if(!response.ok)throw new Error(`Reaction removal failed: ${response.status}`);
        if(messageDetails.open&&detailMessageId===operation.messageId)status.textContent='';
      }catch(error){
        console.error('Could not remove reaction',error);
        if(messageDetails.open&&detailMessageId===operation.messageId){
          status.textContent='Could not remove reaction. Please try again.';
        }else{
          showToast('could not remove reaction');
        }
      }finally{
        detailRemoval=null;
        if(messageDetails.open&&detailMessageId===operation.messageId){
          const active=messageDetails.querySelector('.message-details-remove-reaction');
          if(active)active.disabled=false;
        }
      }
    });
    messageDetails.addEventListener('keydown',event=>{
      if(event.key==='Escape'){
        event.preventDefault();
        messageDetails.close();
      }
    });
    messageDetails.querySelector('.message-details-tabs').addEventListener('click',event=>{
      const tab=event.target.closest('[role=tab]');
      if(!tab)return;
      if(!detailRemoval)messageDetails.querySelector('.message-details-status').textContent='';
      pendingDetailReactionId=undefined;
      detailReactionId=tab.dataset.emojiId;
      renderMessageDetails(document.getElementById(detailMessageId));
      messageDetails.querySelector('[aria-selected=true]').focus();
    });
    messageDetails.querySelector('.message-details-tabs').addEventListener('keydown',event=>{
      if(!['ArrowLeft','ArrowRight','Home','End'].includes(event.key))return;
      const tabs=[...messageDetails.querySelectorAll('[role=tab]')];
      const current=tabs.indexOf(document.activeElement);
      if(current<0)return;
      event.preventDefault();
      const next=event.key==='Home'?0:event.key==='End'?tabs.length-1:
        (current+(event.key==='ArrowRight'?1:-1)+tabs.length)%tabs.length;
      tabs[next].click();
    });
  }
  detailMessageId=message.id;
  detailReactionId=undefined;
  pendingDetailReactionId=undefined;
  messageDetails.querySelector('.message-details-status').textContent='';
  renderMessageDetails(message);
  messageDetails.showModal();
}

document.addEventListener('click',event=>{
  if(!matchMedia('(max-width: 47.99rem)').matches||messageDetails?.open)return;
  const button=event.target.closest('.message-details-button');
  const message=event.target.closest('#messages .message');
  if(!button&&(!message||event.target.closest('a,button,summary,input,textarea,select,video,.reaction,.embedded-reaction')||!getSelection().isCollapsed))return;
  if(message?.id)openMessageDetails(message);
});
document.addEventListener('htmx:afterSettle',event=>{
  if(!messageDetails?.open)return;
  const message=document.getElementById(detailMessageId);
  const target=event.detail?.target||event.target;
  if(target?.id!==detailMessageId&&!target?.contains?.(message))return;
  if(message)renderMessageDetails(message);
  else messageDetails.close();
});
function showReactionPreview(target){
  const popup=target?.querySelector(':scope > .reactor-popup,:scope > .embedded-reaction-preview');
  if(!popup)return;
  if(!popup.matches(':popover-open'))popup.showPopover();
  requestAnimationFrame(()=>positionPopover(popup,target,true));
}
function hideReactionPreview(target){
  const popup=target?.querySelector(':scope > .reactor-popup,:scope > .embedded-reaction-preview');
  if(popup?.matches(':popover-open')&&!target.matches(':focus'))popup.hidePopover();
}
document.addEventListener('pointerover',event=>showReactionPreview(event.target.closest('.reaction,.embedded-reaction')));
document.addEventListener('pointerout',event=>{
  const target=event.target.closest('.reaction,.embedded-reaction');
  if(target&&!target.contains(event.relatedTarget))hideReactionPreview(target);
});
document.addEventListener('focusin',event=>showReactionPreview(event.target.closest('.reaction,.embedded-reaction')));
document.addEventListener('focusout',event=>{
  const target=event.target.closest('.reaction,.embedded-reaction');
  if(target&&!target.contains(event.relatedTarget))hideReactionPreview(target);
});
function positionPopover(popup,anchor,center=false){
  if(!anchor?.isConnected||!popup?.isConnected)return;
  const viewport=window.visualViewport;
  const left=viewport?.offsetLeft||0;
  const top=viewport?.offsetTop||0;
  const width=viewport?.width||innerWidth;
  const height=viewport?.height||innerHeight;
  const box=anchor.getBoundingClientRect();
  const bounds=popup.getBoundingClientRect();
  popup.style.inset='auto';
  popup.style.margin='0';
  const desiredLeft=center?box.left+(box.width-bounds.width)/2:box.right-bounds.width;
  popup.style.left=Math.max(left+8,Math.min(desiredLeft,left+width-bounds.width-8))+'px';
  const desiredTop=box.top-bounds.height-8;
  popup.style.top=Math.max(top+8,Math.min(desiredTop>=top+8?desiredTop:box.bottom+8,top+height-bounds.height-8))+'px';
}

function initializeDetailPopovers(){
  document.querySelectorAll('details').forEach(details=>{
    if(details.dataset.popupPositioned)return;
    const panel=details.matches('.header-profile,.new-thread,.thread-popover')?
      details.querySelector(':scope > nav,:scope > form'):null;
    if(!panel)return;
    details.dataset.popupPositioned='true';
    const place=()=>{
      if(!details.open)return;
      requestAnimationFrame(()=>{
        panel.style.position='fixed';
        positionPopover(panel,details.querySelector(':scope > summary'));
      });
    };
    details.addEventListener('toggle',place);
    window.visualViewport?.addEventListener('resize',place);
    window.visualViewport?.addEventListener('scroll',place);
  });
}

let deferredInstallPrompt;
window.addEventListener('beforeinstallprompt',event=>{
  event.preventDefault();
  deferredInstallPrompt=event;
  document.querySelectorAll('.install-app').forEach(button=>button.hidden=false);
});

function initializeInstallHelp(){
  const standalone=matchMedia('(display-mode: standalone)').matches||navigator.standalone;
  if(standalone)return;
  const ios=/iPad|iPhone|iPod/.test(navigator.userAgent);
  document.querySelectorAll('.install-copy').forEach(copy=>{
    if(ios)copy.textContent='In Safari, tap Share, then Add to Home Screen.';
    else if(/Android/.test(navigator.userAgent))copy.textContent='In Chrome, choose Install app from the menu, or use the install button when available.';
  });
  document.querySelectorAll('.install-app').forEach(button=>{
    button.addEventListener('click',async()=>{
      if(!deferredInstallPrompt)return;
      deferredInstallPrompt.prompt();
      await deferredInstallPrompt.userChoice;
      deferredInstallPrompt=null;
      button.hidden=true;
    });
  });
}

async function enablePushNotifications(){
  if(!('PushManager' in window)||!('Notification' in window))return false;
  const configResponse=await fetch('/push/config');
  if(!configResponse.ok)throw new Error(`Push config failed: ${configResponse.status}`);
  const {publicKey}=await configResponse.json();
  const registration=await navigator.serviceWorker.ready;
  const permission=await Notification.requestPermission();
  if(permission!=='granted')return false;
  const padding='='.repeat((4-publicKey.length%4)%4);
  const bytes=Uint8Array.from(atob((publicKey+padding).replace(/-/g,'+').replace(/_/g,'/')),character=>character.charCodeAt(0));
  const subscription=await registration.pushManager.subscribe({userVisibleOnly:true,applicationServerKey:bytes});
  const response=await fetch('/push/subscribe',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify(subscription.toJSON())});
  if(!response.ok)throw new Error(`Subscription failed: ${response.status}`);
  return true;
}

function initializeOnboarding(){
  const hint=document.querySelector('.onboarding-hint');
  if(!hint||localStorage.getItem('cheep:onboarding-complete')==='true')return;
  hint.hidden=false;
  const pushButton=hint.querySelector('.push-onboard');
  const pushSupported='PushManager' in window&&'Notification' in window;
  if(!pushSupported){
    pushButton.hidden=true;
  }else if(Notification.permission==='granted'){
    enablePushNotifications().then(enabled=>{
      if(enabled)hint.querySelector('.onboarding-status').textContent='Notifications enabled.';
    }).catch(error=>{
      console.error('Could not finish enabling push notifications',error);
      hint.querySelector('.onboarding-status').textContent='Could not enable notifications.';
    });
  }
  const dismiss=()=>{hint.hidden=true;localStorage.setItem('cheep:onboarding-complete','true');};
  hint.querySelector('.onboarding-close').addEventListener('click',dismiss);
  hint.querySelector('.onboarding-done').addEventListener('click',dismiss);
  pushButton.addEventListener('click',async event=>{
    event.currentTarget.disabled=true;
    try{
      const enabled=await enablePushNotifications();
      hint.querySelector('.onboarding-status').textContent=enabled?'Notifications enabled.':'Notification permission was not granted.';
      if(enabled)setTimeout(dismiss,1200);
    }catch(error){
      console.error('Could not enable push notifications',error);
      hint.querySelector('.onboarding-status').textContent='Could not enable notifications.';
    }finally{
      event.currentTarget.disabled=false;
    }
  });
}

function initializeDefaultPushPrompt(){
  if(!('Notification' in window)||!('PushManager' in window))return;
  document.querySelectorAll('form[action="/login"],form[action^="/invite/"]').forEach(form=>{
    form.addEventListener('submit',async event=>{
      if(localStorage.getItem('cheep:push-prompted')==='true')return;
      event.preventDefault();
      localStorage.setItem('cheep:push-prompted','true');
      try{
        await Notification.requestPermission();
      }catch(error){
        console.warn('Could not request notification permission',error);
      }
      form.submit();
    });
  });
}

if('serviceWorker' in navigator){
  window.addEventListener('load',()=>navigator.serviceWorker.register('/service-worker.js').catch(error=>{
    console.warn('Could not register service worker',error);
  }));
}
async function initializePushSettings(){
  const section=document.querySelector('.push-settings');
  if(!section||!('PushManager' in window))return;
  const button=section.querySelector('.push-toggle');
  const status=section.querySelector('.push-status');
  const configResponse=await fetch('/push/config');
  if(!configResponse.ok)return;
  await configResponse.json();
  const registration=await navigator.serviceWorker.ready;
  const refresh=async()=>{
    const subscription=await registration.pushManager.getSubscription();
    button.textContent=subscription?'Disable notifications':'Enable notifications';
    button.dataset.enabled=String(Boolean(subscription));
  };
  section.hidden=false;
  await refresh();
  button.addEventListener('click',async()=>{
    button.disabled=true;
    try{
      const existing=await registration.pushManager.getSubscription();
      if(existing){
        await fetch('/push/unsubscribe',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify(existing.toJSON())});
        await existing.unsubscribe();
        status.textContent='Notifications disabled.';
      }else{
        const enabled=await enablePushNotifications();
        if(!enabled){
          status.textContent='Notification permission was not granted.';
          return;
        }
        status.textContent='Notifications enabled.';
      }
      await refresh();
    }catch(error){
      console.error('Could not update push notifications',error);
      status.textContent='Could not update push notifications.';
    }finally{
      button.disabled=false;
    }
  });
}
initComposer(currentLayout());
initializeChat(currentLayout());
if(typeof decorateMentions==='function')decorateMentions(currentLayout());
initializeTheme();
initializeLocalTimes();
initializeSearchFilters();
initializeInvite();
initializeInstallHelp();
initializeDefaultPushPrompt();
initializeOnboarding();
initializeDetailPopovers();
document.addEventListener('htmx:afterSettle',()=>{
  initializeLocalTimes();
  initializeDetailPopovers();
});
initializePushSettings().catch(error=>{
  console.error('Could not initialize push notifications',error);
  document.querySelector('.push-status')?.replaceChildren(document.createTextNode('Could not check push notifications.'));
});
try{
  const pending=JSON.parse(sessionStorage.getItem('cheep:undo')||'null');
  if(pending)showUndoBanner(pending);
}catch(error){
  sessionStorage.removeItem('cheep:undo');
}
