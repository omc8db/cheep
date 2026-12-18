
const composer=document.querySelector('.composer textarea');
const fileInput=document.querySelector('.composer input[type=file]');
function resize(){composer.style.height='auto';composer.style.height=Math.min(composer.scrollHeight,160)+'px';}
function clearComposer(){
  composer.form.reset();
  document.querySelector('.attachment-preview').replaceChildren();
  resize();
}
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
