
function letterEmojiTile(unicode){
  const code=unicode?.codePointAt(0);
  if(!code||unicode.length!==2||code<0x1F1E6||code>0x1F1FF)return null;
  const tile=document.createElement('span');
  tile.className='letter-emoji';
  tile.setAttribute('role','img');
  tile.textContent=String.fromCharCode(65+code-0x1F1E6);
  tile.setAttribute('aria-label',tile.textContent);
  return tile;
}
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
function updateMessageDetailsChoices(picker){
  if(picker.dataset.submitting)return;
  const message=document.getElementById('message-'+picker.dataset.messageId);
  const userId=currentLayout()?.dataset.userId;
  const mine=new Set([...message?.querySelectorAll('.reaction')||[]]
    .filter(reaction=>[...reaction.querySelectorAll('.reactor')].some(reactor=>reactor.dataset.userId===userId))
    .map(reaction=>reaction.dataset.emojiId));
  picker.querySelectorAll('.reaction-choice').forEach(button=>{
    button.disabled=mine.has(button.dataset.emojiId);
    button.title=button.disabled?'You already gave this reaction':'';
  });
}
function renderReactionChoices(popup,emojiCatalog,filter=''){
  const options=popup.querySelector('.reaction-options');
  options.replaceChildren();
  const term=filter.toLowerCase();
  const recent=new Set(recentReactions);
  // A single letter or digit should surface its letter or keycap emoji first.
  const exact=e=>Boolean(term)&&(e.name===term||(term.length===1&&(e.name==='regional_indicator_'+term||Boolean(e.unicode?.startsWith(term)))));
  const shown=emojiCatalog
    .filter(e=>e.name.toLowerCase().includes(term)||e.unicode?.includes(term))
    .sort((a,b)=>Number(exact(b))-Number(exact(a))||Number(Boolean(b.filename))-Number(Boolean(a.filename))||Number(recent.has(b.id))-Number(recent.has(a.id))||a.name.localeCompare(b.name));
  for(const emoji of shown.slice(0,100)){
    const button=document.createElement('button');
    button.type='button';button.className='reaction-choice';button.dataset.emojiId=emoji.id;
    if(emoji.unicode){button.append(letterEmojiTile(emoji.unicode)||document.createTextNode(emoji.unicode),document.createTextNode(' '));}
    else if(emoji.filename){
      const image=document.createElement('img');
      image.src='/uploads/reactions/'+emoji.filename;image.alt='';
      button.append(image);
    }
    button.append(document.createTextNode(emoji.name));
    options.append(button);
  }
  if(popup.matches('.message-details-picker'))updateMessageDetailsChoices(popup);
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
  if(event.target.matches('.reaction-popup input,.message-details-picker input')){
    const popup=event.target.closest('.reaction-popup,.message-details-picker');
    try{
      const catalog=await loadEmojiCatalog();
      if(popup.isConnected){
        if(popup.matches('.message-details-picker'))popup.querySelector('.reaction-status').textContent='';
        renderReactionChoices(popup,catalog,event.target.value);
      }
    }catch(error){
      if(popup.matches('.message-details-picker'))showMessageDetailsCatalogError(popup,error);
      else{
        console.error('Could not load emoji catalog',error);
        popup.querySelector('.reaction-options').textContent='Could not load reactions. Close and reopen to retry.';
      }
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
  const picker=choice.closest('.reaction-picker,.message-details-picker');
  const id=Number(choice.dataset.emojiId);
  const body=new URLSearchParams({emoji_id:String(id)});
  preserveMessageViewport();
  const detailPicker=picker.matches('.message-details-picker');
  if(detailPicker){
    if(picker.dataset.submitting)return;
    picker.dataset.submitting='true';
    picker.querySelector('input').disabled=true;
    picker.querySelectorAll('.reaction-choice').forEach(button=>button.disabled=true);
    picker.querySelector('.reaction-status').textContent='Adding reaction…';
  }
  try{
    const response=await fetch('/messages/'+picker.dataset.messageId+'/react',{
      method:'POST',headers:{'Content-Type':'application/x-www-form-urlencoded'},body
    });
    if(!response.ok)throw new Error(`Reaction request failed: ${response.status}`);
    const updated=[id,...recentReactions.filter(x=>x!==id)].slice(0,12);
    recentReactions.splice(0,recentReactions.length,...updated);
    try{
      localStorage.setItem('cheep-reactions',JSON.stringify(updated));
    }catch(error){
      console.error('Could not save recent reactions',error);
    }
    if(detailPicker){
      messageDetailsReactionAdded(picker,id);
    }else{
      const popup=picker.querySelector('.reaction-popup');
      if(popup.matches(':popover-open')) popup.hidePopover();
      picker.removeAttribute('open');
    }
  }catch(error){
    console.error('Could not add reaction',error);
    if(detailPicker&&picker.isConnected){
      delete picker.dataset.submitting;
      picker.querySelector('input').disabled=false;
      const catalog=await loadEmojiCatalog();
      renderReactionChoices(picker,catalog,picker.querySelector('input').value);
      picker.querySelector('.reaction-status').textContent='Could not add reaction. Please try again.';
    }else{
      showToast('could not add reaction');
    }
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
