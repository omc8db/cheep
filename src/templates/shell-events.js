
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
