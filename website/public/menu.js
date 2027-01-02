{
// The menus, and on a phone the button they are all behind.
const header=document.querySelector('header'),menu=document.getElementById('menu'),sheet=header.querySelector('.sheet');
const groups=[...header.querySelectorAll('.group')];
const tops=groups.map(g=>g.querySelector('.top')),panels=groups.map(g=>g.querySelector('.panel'));
const phone=matchMedia('(max-width: 600px)'),mouse=matchMedia('(hover: hover) and (min-width: 601px)');
let shown=-1,wait,hovered=false;
const fit=()=>{if(shown<0||phone.matches)return;const {offsetWidth:w,offsetHeight:h}=panels[shown];sheet.style.width=w+'px';sheet.style.height=h+'px';
  header.style.setProperty('--w',w+'px');header.style.setProperty('--h',h+'px')};
// Shows one menu, or none for -1.
const show=to=>{clearTimeout(wait);
  if(to===shown)return;
  const from=shown;shown=to;
  // The contents pass across: the old leaves on one side as the new arrives from the other.
  if(from>=0&&to>=0){panels[from].style.setProperty('--from',from<to?-1:1);
    const next=panels[to];next.classList.add('still');next.style.setProperty('--from',to<from?-1:1);next.offsetWidth;next.classList.remove('still')}
  else if(to>=0)panels[to].style.setProperty('--from',0);
  panels.forEach((p,i)=>{p.classList.toggle('on',i===to);p.inert=i!==to;tops[i].setAttribute('aria-expanded',i===to)});
  // Opening from nothing, the sheet is already the right size. Between menus, it glides to it.
  if(from<0){header.classList.add('still');fit();header.offsetWidth;header.classList.remove('still')}else fit();
  sheet.classList.toggle('on',to>=0);header.classList.toggle('showing',to>=0&&!phone.matches)};
panels.forEach(p=>p.inert=true);
const open=to=>{header.classList.toggle('open',to);menu.setAttribute('aria-expanded',to);if(!to)show(-1)};
menu.addEventListener('click',e=>{const to=menu.getAttribute('aria-expanded')!=='true';open(to);
  // Opened from the keyboard, the next key must be among the menus.
  if(to&&e.detail===0)tops[0].focus()});
// A mouse opens a menu by resting on it. A touch or a key opens it by pressing.
groups.forEach((group,i)=>{
  group.addEventListener('pointerenter',e=>{if(e.pointerType!=='mouse'||!mouse.matches)return;clearTimeout(wait);
    if(shown!==i){hovered=true;show(i)}});
  group.addEventListener('pointerleave',e=>{if(e.pointerType!=='mouse'||!mouse.matches)return;
    clearTimeout(wait);wait=setTimeout(()=>show(-1),180)});
  // A click on a menu that hovering has just opened must not shut it again.
  tops[i].addEventListener('click',e=>{if(hovered&&shown===i&&e.detail>0)hovered=false;else{hovered=false;show(shown===i?-1:i)}});
  group.addEventListener('focusout',e=>{if(!phone.matches&&shown===i&&e.relatedTarget&&!group.contains(e.relatedTarget))show(-1)});
});
// The menu covers the page, so it shuts when the keyboard goes on to the page.
header.addEventListener('focusout',e=>{if(e.relatedTarget&&!header.contains(e.relatedTarget))open(false)});
addEventListener('keydown',e=>{if(e.key!=='Escape')return;
  if(shown>=0){const top=tops[shown];show(-1);top.focus()}else if(header.classList.contains('open')){open(false);menu.focus()}});
addEventListener('click',e=>{if(!header.contains(e.target)||e.target.matches('.veil'))show(-1)});
header.addEventListener('click',e=>{if(e.target.closest('a'))open(false)});
addEventListener('resize',fit);
phone.addEventListener('change',()=>open(false));
// Coming back to a page must not find a menu still open.
addEventListener('pageshow',()=>open(false));
}
