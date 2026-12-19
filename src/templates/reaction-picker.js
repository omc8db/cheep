
let emojiCatalogPromise;
function loadEmojiCatalog(){
  if(!emojiCatalogPromise){
    emojiCatalogPromise=fetch('/emoji-catalog').then(response=>{
      if(!response.ok)throw new Error(`Emoji catalog request failed: ${response.status}`);
      return response.json();
    }).catch(error=>{
      emojiCatalogPromise=null;
      throw error;
    });
  }
  return emojiCatalogPromise;
}
const recentReactions=JSON.parse(localStorage.getItem('cheep-reactions')||'[]');
function renderReactionChoices(popup,emojiCatalog,filter=''){
  const options=popup.querySelector('.reaction-options');
  options.replaceChildren();
  const term=filter.toLowerCase();
  const recent=new Set(recentReactions);
  const shown=emojiCatalog
    .filter(e=>e.name.toLowerCase().includes(term)||e.unicode?.includes(term))
    .sort((a,b)=>Number(Boolean(b.filename))-Number(Boolean(a.filename))||Number(recent.has(b.id))-Number(recent.has(a.id))||a.name.localeCompare(b.name));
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
document.addEventListener('toggle',async event=>{
  if(event.target.matches('.reaction-picker')&&event.target.open){
    const popup=event.target.querySelector('.reaction-popup');
    popup.showPopover();
    const summary=event.target.querySelector('summary');
    const placePopup=()=>{
      const anchor=summary.getBoundingClientRect();
      const bounds=popup.getBoundingClientRect();
      popup.style.inset='auto';
      popup.style.margin='0';
      popup.style.left=Math.max(8,Math.min(anchor.right-bounds.width,innerWidth-bounds.width-8))+'px';
      popup.style.top=Math.max(8,anchor.top-bounds.height-8)+'px';
    };
    requestAnimationFrame(()=>{
      placePopup();
      popup.querySelector('input').focus();
    });
    try{
      const catalog=await loadEmojiCatalog();
      if(event.target.open)renderReactionChoices(popup,catalog,popup.querySelector('input').value);
    }catch(error){
      console.error('Could not load emoji catalog',error);
      popup.querySelector('.reaction-options').textContent='Could not load reactions. Close and reopen to retry.';
    }
  }
},true);
document.addEventListener('input',async event=>{
  if(event.target.matches('.reaction-popup input')){
    try{
      const catalog=await loadEmojiCatalog();
      renderReactionChoices(event.target.closest('.reaction-popup'),catalog,event.target.value);
    }catch(error){
      console.error('Could not load emoji catalog',error);
      event.target.closest('.reaction-popup').querySelector('.reaction-options').textContent='Could not load reactions. Close and reopen to retry.';
    }
  }
});
document.addEventListener('click',async event=>{
  const reaction=event.target.closest('.reaction[data-emoji-id]');
  if(reaction && !event.target.closest('.reactor-popup')){
    const id=Number(reaction.dataset.emojiId);
    const body=new URLSearchParams({emoji_id:String(id)});
    preserveMessageViewport();
    await fetch('/messages/'+reaction.dataset.messageId+'/react',{
      method:'POST',headers:{'Content-Type':'application/x-www-form-urlencoded'},body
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
  preserveMessageViewport();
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
