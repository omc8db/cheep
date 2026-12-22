function positionComposerPopup(popup,composer){
  if(!popup.matches(':popover-open')||!composer.isConnected)return;
  const viewport=window.visualViewport;
  const visibleLeft=viewport?.offsetLeft||0;
  const visibleTop=viewport?.offsetTop||0;
  const width=viewport?.width||innerWidth;
  const height=viewport?.height||innerHeight;
  const anchor=composer.getBoundingClientRect();
  popup.style.inset='auto';
  popup.style.margin='0';
  popup.style.maxWidth=Math.max(0,width-16)+'px';
  // iOS pans the layout viewport above the keyboard, so anchor-relative space is unreliable.
  const keyboardOpen=height<innerHeight-100||visibleTop>0;
  if(keyboardOpen){
    popup.style.maxHeight=Math.max(0,height-16)+'px';
    const bounds=popup.getBoundingClientRect();
    popup.style.left=Math.max(visibleLeft+8,Math.min(anchor.left,visibleLeft+width-bounds.width-8))+'px';
    popup.style.top=(visibleTop+8)+'px';
    return;
  }
  popup.style.maxHeight=Math.max(0,anchor.top-visibleTop-16)+'px';
  const bounds=popup.getBoundingClientRect();
  popup.style.left=Math.max(visibleLeft+8,Math.min(anchor.left,visibleLeft+width-bounds.width-8))+'px';
  popup.style.top=Math.max(visibleTop+8,anchor.top-bounds.height-8)+'px';
}

function repositionComposerPopups(){
  requestAnimationFrame(()=>{
    const root=document.getElementById('layout');
    const composer=root?.querySelector('.composer textarea');
    if(composer)root.querySelectorAll('.mention-popup:popover-open').forEach(popup=>positionComposerPopup(popup,composer));
  });
}
window.visualViewport?.addEventListener('resize',repositionComposerPopups);
window.visualViewport?.addEventListener('scroll',repositionComposerPopups);
window.addEventListener('resize',repositionComposerPopups);

function initComposer(root){
  if(!root||root.dataset.composerInitialized)return;
  const composer=root?.querySelector('.composer textarea');
  const fileInput=root?.querySelector('.composer input[type=file]');
  if(!composer||!fileInput)return;
  root.dataset.composerInitialized='true';
  const preview=root.querySelector('.attachment-preview');
  let selectedFiles=[];
  let submittedDraft;
  const userCatalog=JSON.parse(root.querySelector('#user-catalog')?.textContent||'[]');
  const mentionPopup=document.createElement('div');
  mentionPopup.className='mention-popup';
  mentionPopup.setAttribute('popover','auto');
  mentionPopup.innerHTML='<div class="mention-options"></div><input type="search" placeholder="Find a person" aria-label="Find a person" autocomplete="off">';
  root.append(mentionPopup);
  const mentionInput=mentionPopup.querySelector('input');
  let mentionStart=-1;
  const reactionPopup=document.createElement('div');
  reactionPopup.className='mention-popup reaction-composer-popup';
  reactionPopup.setAttribute('popover','auto');
  reactionPopup.innerHTML='<div class="mention-options reaction-composer-options"></div><input type="search" placeholder="Find a reaction" aria-label="Find a reaction" autocomplete="off">';
  root.append(reactionPopup);
  const reactionInput=reactionPopup.querySelector('input');
  let reactionStart=-1;
  let emojiCatalog=[];
  let emojiCatalogLoading;
  const loadComposerEmojiCatalog=()=>{
    if(emojiCatalog.length)return Promise.resolve(emojiCatalog);
    if(!emojiCatalogLoading){
      emojiCatalogLoading=loadEmojiCatalog().then(catalog=>{
        emojiCatalog=catalog;
        return catalog;
      }).catch(error=>{
        emojiCatalogLoading=null;
        throw error;
      });
    }
    return emojiCatalogLoading;
  };
  const closeMentions=()=>{
    if(mentionPopup.matches(':popover-open'))mentionPopup.hidePopover();
  };
  let reactionRequest=0;
  const closeReactions=()=>{
    reactionRequest++;
    if(reactionPopup.matches(':popover-open'))reactionPopup.hidePopover();
  };
  const placePopup=popup=>{
    requestAnimationFrame(()=>positionComposerPopup(popup,composer));
  };
  const insertMention=user=>{
    const end=composer.selectionStart;
    composer.setRangeText('@'+user.username+' ',mentionStart,end,'end');
    closeMentions();
    resize();
    composer.focus();
  };
  const showMentions=filter=>{
    const options=mentionPopup.querySelector('.mention-options');
    options.replaceChildren();
    const term=filter.toLocaleLowerCase();
    for(const user of userCatalog.filter(user=>user.username.toLocaleLowerCase().includes(term)||user.name.toLocaleLowerCase().includes(term))){
      const button=document.createElement('button');
      button.type='button';
      button.className='mention-choice';
      if(user.picture){
        const avatar=document.createElement('img');
        avatar.src=user.picture;
        avatar.alt='';
        button.append(avatar);
      }else{
        const avatar=document.createElement('span');
        avatar.className='mention-avatar-fallback';
        avatar.textContent=user.name.charAt(0);
        button.append(avatar);
      }
      const name=document.createElement('span');
      name.textContent=`${user.name} (@${user.username})`;
      button.append(name);
      button.addEventListener('click',()=>insertMention(user));
      options.append(button);
    }
    if(!mentionPopup.matches(':popover-open'))mentionPopup.showPopover();
    placePopup(mentionPopup);
  };
  const insertReaction=emoji=>{
    const end=composer.selectionStart;
    composer.setRangeText(':'+emoji.name+': ',reactionStart,end,'end');
    closeReactions();
    resize();
    composer.focus();
  };
  const showReactions=async filter=>{
    const request=++reactionRequest;
    let catalog;
    try{
      catalog=await loadComposerEmojiCatalog();
    }catch(error){
      console.error('Could not load emoji catalog',error);
      if(request===reactionRequest)closeReactions();
      return;
    }
    if(request!==reactionRequest||!composer.isConnected)return;
    const options=reactionPopup.querySelector('.reaction-composer-options');
    options.replaceChildren();
    const term=filter.toLocaleLowerCase();
    for(const emoji of catalog.filter(item=>item.name.toLocaleLowerCase().includes(term)).sort((a,b)=>Number(Boolean(b.filename))-Number(Boolean(a.filename))||a.name.localeCompare(b.name)).slice(0,100)){
      const button=document.createElement('button');
      button.type='button';
      button.className='mention-choice';
      if(emoji.filename){
        const image=document.createElement('img');
        image.src='/uploads/reactions/'+emoji.filename;
        image.alt='';
        button.append(image);
      }else{
        const icon=document.createElement('span');
        icon.className='reaction-composer-icon';
        icon.textContent=emoji.unicode||'';
        button.append(icon);
      }
      const label=document.createElement('span');
      label.textContent=':'+emoji.name+':';
      button.append(label);
      button.addEventListener('click',()=>insertReaction(emoji));
      options.append(button);
    }
    if(!reactionPopup.matches(':popover-open'))reactionPopup.showPopover();
    placePopup(reactionPopup);
  };
  const detectMention=()=>{
    const before=composer.value.slice(0,composer.selectionStart);
    const match=before.match(/(?:^|\s)@([^\s@]*)$/);
    if(!match){
      closeMentions();
      mentionStart=-1;
      return;
    }
    mentionStart=composer.selectionStart-match[1].length-1;
    mentionInput.value=match[1];
    showMentions(match[1]);
  };
  const detectReaction=()=>{
    const before=composer.value.slice(0,composer.selectionStart);
    const match=before.match(/(?:^|\s):([A-Za-z0-9_+-]*)$/);
    if(!match){
      closeReactions();
      reactionStart=-1;
      return false;
    }
    reactionStart=composer.selectionStart-match[1].length-1;
    reactionInput.value=match[1];
    showReactions(match[1]);
    return true;
  };
  const resize=()=>{
    composer.style.height='auto';
    composer.style.height=Math.min(composer.scrollHeight,160)+'px';
  };
  window.clearComposer=()=>{
    composer.form.reset();
    selectedFiles=[];
    preview.replaceChildren();
    closeMentions();
    closeReactions();
    resize();
  };
  const status=root.querySelector('.composer-status');
  composer.form.addEventListener('htmx:beforeRequest',event=>{
    if(event.target!==composer.form)return;
    status.textContent='';
    submittedDraft={text:composer.value,files:[...selectedFiles]};
  });
  composer.form.addEventListener('htmx:afterRequest',event=>{
    if(event.target!==composer.form)return;
    if(event.detail.successful){
      if(submittedDraft&&composer.value===submittedDraft.text&&
        selectedFiles.length===submittedDraft.files.length&&
        selectedFiles.every((file,index)=>file===submittedDraft.files[index])){
        clearComposer();
      }else{
        status.textContent='Message sent. Your newer draft has been kept.';
      }
      return;
    }
    const response=event.detail.xhr;
    if(response?.status===401)status.textContent='Your session has expired. Sign in again before sending.';
    else if(response?.status===413||response?.responseText==='upload is too large'){
      status.textContent='Attachments are too large. Remove a file and try again.';
    }else if(response?.responseText==='Unsupported or invalid image. Use JPEG, PNG, GIF or WebP.'){
      status.textContent=response.responseText+' Your draft has been kept.';
    }else{
      status.textContent='Could not send message. Your text and attachments have been kept; please try again.';
    }
  });
  const syncFiles=()=>{
    const transfer=new DataTransfer();
    selectedFiles.forEach(file=>transfer.items.add(file));
    fileInput.files=transfer.files;
  };
  const renderAttachments=()=>{
    preview.replaceChildren();
    selectedFiles.forEach((file,index)=>{
      const item=document.createElement('div');
      item.className='attachment-preview-item';
      if(file.type.startsWith('image/')){
        const image=document.createElement('img');
        image.src=URL.createObjectURL(file);
        image.alt=file.name;
        image.addEventListener('load',()=>URL.revokeObjectURL(image.src),{once:true});
        item.append(image);
      }else{
        const icon=document.createElement('span');
        icon.className='attachment-preview-file';
        icon.textContent=file.name;
        item.append(icon);
      }
      const remove=document.createElement('button');
      remove.type='button';
      remove.className='attachment-remove';
      remove.setAttribute('aria-label',`Remove ${file.name}`);
      remove.textContent='×';
      remove.addEventListener('click',()=>{
        selectedFiles.splice(index,1);
        syncFiles();
        renderAttachments();
      });
      item.append(remove);
      preview.append(item);
    });
  };
  composer.addEventListener('input',()=>{
    resize();
    closeMentions();
    closeReactions();
    if(!detectReaction())detectMention();
  });
  composer.addEventListener('keydown',e=>{
    if(e.key==='Enter'&&!e.shiftKey){
      e.preventDefault();
      composer.form.requestSubmit();
    }else if(e.key==='Escape'){
      closeMentions();
      closeReactions();
    }
  });
  composer.form.querySelector('.composer-controls button').addEventListener('pointerdown',event=>{
    if(event.pointerType==='touch'&&document.activeElement===composer)event.preventDefault();
  });
  composer.addEventListener('dragover',e=>e.preventDefault());
  mentionInput.addEventListener('input',()=>showMentions(mentionInput.value));
  mentionInput.addEventListener('keydown',event=>{
    if(event.key==='Escape'){
      closeMentions();
      composer.focus();
    }
  });
  reactionInput.addEventListener('input',()=>showReactions(reactionInput.value));
  reactionInput.addEventListener('keydown',event=>{
    if(event.key==='Escape'){
      closeReactions();
      composer.focus();
    }
  });
  composer.addEventListener('drop',e=>{
    e.preventDefault();
    selectedFiles=[...e.dataTransfer.files];
    syncFiles();
    renderAttachments();
  });
  root.addEventListener('click',e=>{
    const name=e.target.closest('.username')?.dataset.name;
    if(!name)return;
    const start=composer.selectionStart,end=composer.selectionEnd;
    const user=userCatalog.find(candidate=>candidate.name===name);
    if(!user)return;
    composer.setRangeText('@'+user.username+' ',start,end,'end');
    composer.focus();
  });
  fileInput.addEventListener('change',()=>{
    selectedFiles=[...fileInput.files];
    renderAttachments();
  });
}

function decorateMentions(root){
  const catalogElement=root?.querySelector?.('#user-catalog')||document.getElementById('user-catalog');
  if(!catalogElement)return;
  const users=JSON.parse(catalogElement.textContent||'[]').sort((a,b)=>b.username.length-a.username.length);
  if(!users.length)return;
  const names=users.map(user=>user.username.replace(/[.*+?^${}()|[\]\\]/g,'\\$&'));
  const matcher=new RegExp(`@(${names.join('|')})(?=$|[^\\p{L}\\p{N}_])`,'giu');
  const renderCard=(container,user)=>{
    const card=document.createElement('span');
    card.className='mention-user-card';
    card.setAttribute('popover','manual');
    if(user.picture){
      const image=document.createElement('img');
      image.src=user.picture;
      image.alt='';
      card.append(image);
    }else{
      const fallback=document.createElement('span');
      fallback.className='mention-avatar-fallback';
      fallback.textContent=user.name.charAt(0);
      card.append(fallback);
    }
    const name=document.createElement('strong');
    name.textContent=`${user.name} (@${user.username})`;
    card.append(name);
    container.append(card);
    const show=()=>{
      if(!card.matches(':popover-open'))card.showPopover();
      const anchor=container.getBoundingClientRect();
      const bounds=card.getBoundingClientRect();
      card.style.left=Math.max(8,Math.min(anchor.left+(anchor.width-bounds.width)/2,innerWidth-bounds.width-8))+'px';
      card.style.top=(anchor.top>=bounds.height+8?anchor.top-bounds.height-8:anchor.bottom+8)+'px';
    };
    const hide=()=>{
      if(card.matches(':popover-open'))card.hidePopover();
    };
    container.addEventListener('pointerenter',show);
    container.addEventListener('pointerleave',()=>{if(document.activeElement!==container)hide();});
    container.addEventListener('focus',show);
    container.addEventListener('blur',()=>{if(!container.matches(':hover'))hide();});
  };
  root.querySelectorAll?.('.body .tagged-mention').forEach(element=>{
    if(element.dataset.user)return;
    const user=users.find(candidate=>candidate.username.toLocaleLowerCase()===element.textContent.slice(1).toLocaleLowerCase());
    if(!user)return;
    element.classList.add('mention-tag');
    element.dataset.user=user.name;
    element.tabIndex=0;
    renderCard(element,user);
  });
  const nodes=[];
  for(const body of root.querySelectorAll?.('.body')||[]){
    const walker=document.createTreeWalker(body,NodeFilter.SHOW_TEXT);
    while(walker.nextNode()){
      const node=walker.currentNode;
      if(node.nodeValue?.includes('@')&&!node.parentElement?.closest('.mention-tag,code,pre'))nodes.push(node);
    }
  }
  for(const node of nodes){
    const value=node.nodeValue;
    const fragment=document.createDocumentFragment();
    let cursor=0;
    for(const match of value.matchAll(matcher)){
      fragment.append(value.slice(cursor,match.index));
      const user=users.find(candidate=>candidate.username.toLocaleLowerCase()===match[1].toLocaleLowerCase());
      const mention=document.createElement('span');
      mention.className='mention-tag';
      mention.dataset.user=user.name;
      mention.tabIndex=0;
      mention.textContent=match[0];
      renderCard(mention,user);
      fragment.append(mention);
      cursor=match.index+match[0].length;
    }
    fragment.append(value.slice(cursor));
    node.replaceWith(fragment);
  }
}
