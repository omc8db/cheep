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
}

document.addEventListener('htmx:sseOpen',event=>{
  if(event.detail?.source)activeEventSources.add(event.detail.source);
});
document.addEventListener('htmx:sseClose',event=>{
  if(event.detail?.source)activeEventSources.delete(event.detail.source);
});
document.addEventListener('htmx:beforeSwap',event=>{
  const target=event.detail?.target||event.target;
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
    initializeChat(target);
  }else if(pane&&target?.id==='messages'){
    pane.scrollTop=messageNearBottom?pane.scrollHeight:messageScrollTop;
  }else if(pane&&target?.id==='older-messages'){
    pane.scrollTop=olderScrollTop+pane.scrollHeight-olderScrollHeight;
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
  target?.querySelectorAll?.('.reaction').forEach(reaction=>{
    reaction.classList.remove('bump');
    void reaction.offsetWidth;
    reaction.classList.add('bump');
  });
});
document.addEventListener('htmx:afterSettle',()=>{
  const layout=currentLayout();
  initializeChat(layout);
  decorateMentions(layout);
  scrollTargetIntoView(layout);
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
initializeChat(currentLayout());
decorateMentions(currentLayout());
