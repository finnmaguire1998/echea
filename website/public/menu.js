{
// The menus, and on a phone the button they are all behind.
const header=document.querySelector('header'),menu=document.getElementById('menu');
const groups=[...header.querySelectorAll('nav details')];
const shut=but=>groups.forEach(g=>{if(g!==but)g.open=false});
const open=to=>{header.classList.toggle('open',to);menu.setAttribute('aria-expanded',to);if(!to)shut()};
menu.addEventListener('click',e=>{const to=menu.getAttribute('aria-expanded')!=='true';open(to);
  // Opened from the keyboard, the next key must be among the menus.
  if(to&&e.detail===0)header.querySelector('nav summary').focus()});
// A mouse opens a menu by resting on it. A touch or a key opens it by pressing.
const hovers=matchMedia('(hover: hover) and (min-width: 601px)');
for(const group of groups){
  let wait,hovered=false;
  group.addEventListener('pointerenter',e=>{if(e.pointerType!=='mouse'||!hovers.matches)return;clearTimeout(wait);
    if(!group.open){hovered=true;shut(group);group.open=true}});
  group.addEventListener('pointerleave',e=>{if(e.pointerType!=='mouse'||!hovers.matches)return;
    wait=setTimeout(()=>{if(!group.contains(document.activeElement)||hovered)group.open=false},180)});
  // A click on a menu that hovering has just opened must not shut it again.
  group.firstElementChild.addEventListener('click',e=>{if(hovered&&group.open&&e.detail>0){e.preventDefault();hovered=false}else{hovered=false;if(!group.open)shut(group)}});
  group.addEventListener('focusout',e=>{if(hovers.matches&&e.relatedTarget&&!group.contains(e.relatedTarget))group.open=false});
}
// The menu covers the page, so it shuts when the keyboard goes on to the page.
header.addEventListener('focusout',e=>{if(e.relatedTarget&&!header.contains(e.relatedTarget))open(false)});
addEventListener('keydown',e=>{if(e.key!=='Escape')return;const group=groups.find(g=>g.open);
  if(group){group.open=false;group.firstElementChild.focus()}else if(header.classList.contains('open')){open(false);menu.focus()}});
addEventListener('click',e=>{if(!header.contains(e.target))shut()});
header.addEventListener('click',e=>{if(e.target.closest('a'))open(false)});
// Coming back to a page must not find a menu still open.
addEventListener('pageshow',()=>open(false));
}
