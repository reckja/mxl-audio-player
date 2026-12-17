//! The manual in the browser (`GET /manual`, `GET /manual.md`): `docs/manual.md` and `docs/manual.de.md` are built into the
//! binary and rendered to one self-contained HTML page, read-only, on the web port. The screenshots and icons of the
//! manual are built in too (`GET /manual/img/..`). Print the page from the browser to get a PDF.

use axum::extract::Query;
use axum::http::header;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use pulldown_cmark::{html, CowStr, Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use serde::Deserialize;

const MANUAL_EN: &str = include_str!("../docs/manual.md");
const MANUAL_DE: &str = include_str!("../docs/manual.de.md");

/// Images the manual refers to: path below `docs/`, content type, bytes.
const IMAGES: &[(&str, &str, &[u8])] = &[
    (
        "screenshots/cartwall-menu.png",
        "image/png",
        include_bytes!("../docs/screenshots/cartwall-menu.png"),
    ),
    (
        "screenshots/control-surface.png",
        "image/png",
        include_bytes!("../docs/screenshots/control-surface.png"),
    ),
    (
        "screenshots/controls-dialog.png",
        "image/png",
        include_bytes!("../docs/screenshots/controls-dialog.png"),
    ),
    (
        "screenshots/cue-popup.png",
        "image/png",
        include_bytes!("../docs/screenshots/cue-popup.png"),
    ),
    (
        "screenshots/editor-level-curve.png",
        "image/png",
        include_bytes!("../docs/screenshots/editor-level-curve.png"),
    ),
    (
        "screenshots/editor-markers-grid.png",
        "image/png",
        include_bytes!("../docs/screenshots/editor-markers-grid.png"),
    ),
    (
        "screenshots/editor-pan-curve.png",
        "image/png",
        include_bytes!("../docs/screenshots/editor-pan-curve.png"),
    ),
    (
        "screenshots/editor-surround-pan.png",
        "image/png",
        include_bytes!("../docs/screenshots/editor-surround-pan.png"),
    ),
    (
        "screenshots/export-dialog.png",
        "image/png",
        include_bytes!("../docs/screenshots/export-dialog.png"),
    ),
    (
        "screenshots/fader-start.png",
        "image/png",
        include_bytes!("../docs/screenshots/fader-start.png"),
    ),
    (
        "screenshots/page-cartwall.png",
        "image/png",
        include_bytes!("../docs/screenshots/page-cartwall.png"),
    ),
    (
        "screenshots/page-cuelist.png",
        "image/png",
        include_bytes!("../docs/screenshots/page-cuelist.png"),
    ),
    (
        "screenshots/page-stream-phone.png",
        "image/png",
        include_bytes!("../docs/screenshots/page-stream-phone.png"),
    ),
    (
        "screenshots/routing-channels.png",
        "image/png",
        include_bytes!("../docs/screenshots/routing-channels.png"),
    ),
    (
        "screenshots/routing-matrix.png",
        "image/png",
        include_bytes!("../docs/screenshots/routing-matrix.png"),
    ),
    (
        "screenshots/ui-dark-edit.png",
        "image/png",
        include_bytes!("../docs/screenshots/ui-dark-edit.png"),
    ),
    (
        "screenshots/ui-light.png",
        "image/png",
        include_bytes!("../docs/screenshots/ui-light.png"),
    ),
    (
        "icons/add-player.svg",
        "image/svg+xml",
        include_bytes!("../docs/icons/add-player.svg"),
    ),
    (
        "icons/c-chev.svg",
        "image/svg+xml",
        include_bytes!("../docs/icons/c-chev.svg"),
    ),
    (
        "icons/c-cont.svg",
        "image/svg+xml",
        include_bytes!("../docs/icons/c-cont.svg"),
    ),
    (
        "icons/c-edit.svg",
        "image/svg+xml",
        include_bytes!("../docs/icons/c-edit.svg"),
    ),
    (
        "icons/c-follow.svg",
        "image/svg+xml",
        include_bytes!("../docs/icons/c-follow.svg"),
    ),
    (
        "icons/c-full.svg",
        "image/svg+xml",
        include_bytes!("../docs/icons/c-full.svg"),
    ),
    (
        "icons/c-gear.svg",
        "image/svg+xml",
        include_bytes!("../docs/icons/c-gear.svg"),
    ),
    (
        "icons/c-grip.svg",
        "image/svg+xml",
        include_bytes!("../docs/icons/c-grip.svg"),
    ),
    (
        "icons/c-loop.svg",
        "image/svg+xml",
        include_bytes!("../docs/icons/c-loop.svg"),
    ),
    (
        "icons/c-more.svg",
        "image/svg+xml",
        include_bytes!("../docs/icons/c-more.svg"),
    ),
    (
        "icons/c-next.svg",
        "image/svg+xml",
        include_bytes!("../docs/icons/c-next.svg"),
    ),
    (
        "icons/c-pause.svg",
        "image/svg+xml",
        include_bytes!("../docs/icons/c-pause.svg"),
    ),
    (
        "icons/c-play.svg",
        "image/svg+xml",
        include_bytes!("../docs/icons/c-play.svg"),
    ),
    (
        "icons/c-prev.svg",
        "image/svg+xml",
        include_bytes!("../docs/icons/c-prev.svg"),
    ),
    (
        "icons/c-solo.svg",
        "image/svg+xml",
        include_bytes!("../docs/icons/c-solo.svg"),
    ),
    (
        "icons/c-stop.svg",
        "image/svg+xml",
        include_bytes!("../docs/icons/c-stop.svg"),
    ),
    (
        "icons/c-wave.svg",
        "image/svg+xml",
        include_bytes!("../docs/icons/c-wave.svg"),
    ),
    (
        "icons/c-x.svg",
        "image/svg+xml",
        include_bytes!("../docs/icons/c-x.svg"),
    ),
    (
        "icons/controls.svg",
        "image/svg+xml",
        include_bytes!("../docs/icons/controls.svg"),
    ),
    (
        "icons/downmix.svg",
        "image/svg+xml",
        include_bytes!("../docs/icons/downmix.svg"),
    ),
    (
        "icons/export.svg",
        "image/svg+xml",
        include_bytes!("../docs/icons/export.svg"),
    ),
    (
        "icons/import.svg",
        "image/svg+xml",
        include_bytes!("../docs/icons/import.svg"),
    ),
    (
        "icons/learn.svg",
        "image/svg+xml",
        include_bytes!("../docs/icons/learn.svg"),
    ),
    (
        "icons/library.svg",
        "image/svg+xml",
        include_bytes!("../docs/icons/library.svg"),
    ),
    (
        "icons/monitor.svg",
        "image/svg+xml",
        include_bytes!("../docs/icons/monitor.svg"),
    ),
    (
        "icons/pad-gate.svg",
        "image/svg+xml",
        include_bytes!("../docs/icons/pad-gate.svg"),
    ),
    (
        "icons/pad-loop.svg",
        "image/svg+xml",
        include_bytes!("../docs/icons/pad-loop.svg"),
    ),
    (
        "icons/pad-toggle.svg",
        "image/svg+xml",
        include_bytes!("../docs/icons/pad-toggle.svg"),
    ),
    (
        "icons/theme-auto.svg",
        "image/svg+xml",
        include_bytes!("../docs/icons/theme-auto.svg"),
    ),
    (
        "icons/theme-dark.svg",
        "image/svg+xml",
        include_bytes!("../docs/icons/theme-dark.svg"),
    ),
    (
        "icons/theme-light.svg",
        "image/svg+xml",
        include_bytes!("../docs/icons/theme-light.svg"),
    ),
    (
        "icons/waveform.svg",
        "image/svg+xml",
        include_bytes!("../docs/icons/waveform.svg"),
    ),
];

#[derive(Deserialize)]
pub struct LangQuery {
    lang: Option<String>,
}

fn is_de(q: &LangQuery) -> bool {
    q.lang
        .as_deref()
        .is_some_and(|l| l.to_ascii_lowercase().starts_with("de"))
}

/// A heading text as an anchor: lower case, letters and digits, other runs become one `-`.
fn slug(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars().flat_map(char::to_lowercase) {
        if c.is_alphanumeric() {
            out.push(c);
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_end_matches('-').to_string()
}

/// Render the markdown: headings get an id, the table of contents lists the `##` headings, and the relative
/// links of the repository (`screenshots/..`, `icons/..`, the other language) point at this server.
pub fn render(markdown: &str, de: bool) -> String {
    let opts = Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    let events: Vec<Event> = Parser::new_ext(markdown, opts).collect();
    // pass 1: heading texts, to number duplicates and to build the table of contents
    let mut heads: Vec<(HeadingLevel, String)> = Vec::new();
    let mut cur: Option<(HeadingLevel, String)> = None;
    for e in &events {
        match e {
            Event::Start(Tag::Heading { level, .. }) => cur = Some((*level, String::new())),
            Event::Text(t) | Event::Code(t) => {
                if let Some((_, s)) = cur.as_mut() {
                    s.push_str(t);
                }
            }
            Event::End(TagEnd::Heading(_)) => heads.extend(cur.take()),
            _ => {}
        }
    }
    let mut seen: Vec<String> = Vec::new();
    let ids: Vec<String> = heads
        .iter()
        .map(|(_, t)| {
            let base = slug(t);
            let n = seen.iter().filter(|s| **s == base).count();
            seen.push(base.clone());
            if n == 0 {
                base
            } else {
                format!("{base}-{n}")
            }
        })
        .collect();
    // pass 2: put the ids on the headings
    let mut k = 0;
    let events: Vec<Event> = events
        .into_iter()
        .map(|e| match e {
            Event::Start(Tag::Heading {
                level,
                classes,
                attrs,
                ..
            }) => {
                let id = ids.get(k).cloned().map(CowStr::from);
                k += 1;
                Event::Start(Tag::Heading {
                    level,
                    id,
                    classes,
                    attrs,
                })
            }
            other => other,
        })
        .collect();
    let mut body = String::new();
    html::push_html(&mut body, events.into_iter());
    let body = body
        .replace("src=\"screenshots/", "src=\"/manual/img/screenshots/")
        .replace("src=\"icons/", "src=\"/manual/img/icons/")
        .replace("href=\"manual.de.md\"", "href=\"/manual?lang=de\"")
        .replace("href=\"manual.md\"", "href=\"/manual?lang=en\"");
    let toc: String = heads
        .iter()
        .zip(&ids)
        .filter(|((l, _), _)| matches!(*l, HeadingLevel::H2 | HeadingLevel::H3))
        .map(|((l, t), id)| {
            let c = if *l == HeadingLevel::H2 { "l2" } else { "l3" };
            format!("<a class=\"{c}\" href=\"#{id}\">{}</a>", escape(t))
        })
        .collect();
    let title = heads
        .first()
        .map(|(_, t)| t.clone())
        .unwrap_or_else(|| "Manual".into());
    let md_name = if de { "manual.de.md" } else { "manual.md" };
    let l = if de { &LABELS_DE } else { &LABELS_EN };
    let other = if de { "en" } else { "de" };
    let lang = if de { "de" } else { "en" };
    format!(
        "<!doctype html><html lang=\"{lang}\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><title>{}</title><style>{CSS}</style></head><body data-none=\"{}\" data-count=\"{}\"><header class=\"bar\"><button id=\"tocBtn\" type=\"button\" aria-expanded=\"false\" aria-controls=\"side\">{}</button><div class=\"sbox\"><input id=\"q\" type=\"search\" autocomplete=\"off\" spellcheck=\"false\" placeholder=\"{}\" aria-label=\"{}\"><span id=\"cnt\" aria-live=\"polite\"></span><button id=\"prev\" type=\"button\" title=\"{}\" aria-label=\"{}\">&#9650;</button><button id=\"next\" type=\"button\" title=\"{}\" aria-label=\"{}\">&#9660;</button><div id=\"res\" hidden></div></div><a href=\"/manual?lang={other}\">{}</a><a href=\"/manual.md?lang={lang}\" download=\"{md_name}\">{}</a><a href=\"/\">aPlay</a></header><div class=\"wrap\"><aside id=\"side\"><nav aria-label=\"{}\"><h2>{}</h2>{toc}</nav></aside><main id=\"doc\">{body}</main></div><script>{JS}</script></body></html>",
        escape(&title),
        l.none,
        l.count,
        l.contents,
        l.placeholder,
        l.search,
        l.prev,
        l.prev,
        l.next,
        l.next,
        l.other,
        l.download,
        l.contents,
        l.contents,
    )
}

struct Labels {
    contents: &'static str,
    placeholder: &'static str,
    search: &'static str,
    prev: &'static str,
    next: &'static str,
    none: &'static str,
    count: &'static str,
    other: &'static str,
    download: &'static str,
}

const LABELS_EN: Labels = Labels {
    contents: "Contents",
    placeholder: "Search the manual  ( / )",
    search: "Search the manual",
    prev: "Previous hit (Shift+Enter)",
    next: "Next hit (Enter)",
    none: "No results",
    count: "of",
    other: "Deutsch",
    download: "Download as Markdown",
};

const LABELS_DE: Labels = Labels {
    contents: "Inhalt",
    placeholder: "Im Handbuch suchen  ( / )",
    search: "Im Handbuch suchen",
    prev: "Vorheriger Treffer (Umschalt+Eingabe)",
    next: "Nächster Treffer (Eingabe)",
    none: "Keine Treffer",
    count: "von",
    other: "English",
    download: "Als Markdown laden",
};

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

const CSS: &str = r#":root{color-scheme:light dark;--bg:#fff;--fg:#1d2127;--mut:#5b6573;--ln:#d5d9df;--acc:#0b6bcb;--code:#f1f3f6;--hit:#ffe58a;--cur:#ff9f43}
@media(prefers-color-scheme:dark){:root{--bg:#14171b;--fg:#e4e7eb;--mut:#9aa4b2;--ln:#303640;--acc:#6db3ff;--code:#1e232a;--hit:#6b5a12;--cur:#a8531a}}
html{scroll-behavior:smooth;scroll-padding-top:70px}
body{margin:0;background:var(--bg);color:var(--fg);font:16px/1.55 system-ui,-apple-system,Segoe UI,Roboto,sans-serif}
.bar{position:sticky;top:0;z-index:5;display:flex;gap:14px;align-items:center;padding:8px 20px;background:var(--bg);border-bottom:1px solid var(--ln);font-size:14px}
.bar button{font:inherit;color:var(--fg);background:var(--code);border:1px solid var(--ln);border-radius:6px;padding:4px 9px;cursor:pointer}
#tocBtn{display:none}
.sbox{position:relative;display:flex;gap:6px;align-items:center;flex:1;max-width:560px}
#q{flex:1;min-width:0;font:inherit;padding:6px 10px;border:1px solid var(--ln);border-radius:6px;background:var(--bg);color:var(--fg)}
#cnt{color:var(--mut);white-space:nowrap;min-width:3.5em;text-align:right}
#res{position:absolute;left:0;right:0;top:100%;margin-top:6px;max-height:60vh;overflow:auto;background:var(--bg);border:1px solid var(--ln);border-radius:8px;box-shadow:0 8px 24px #0004}
#res[hidden]{display:none}
#res a{display:block;padding:8px 12px;border-bottom:1px solid var(--ln);text-decoration:none;color:var(--fg)}
#res a:last-child{border-bottom:0}#res a:hover,#res a:focus{background:var(--code)}
#res b{display:block;color:var(--acc)}#res span{font-size:13px;color:var(--mut)}#res .none{padding:10px 12px;color:var(--mut)}
.bar>a{white-space:nowrap}.bar .sbox+a{margin-left:auto}
.wrap{display:flex;max-width:1280px;margin:0 auto}
#side{flex:0 0 270px;position:sticky;top:50px;align-self:flex-start;max-height:calc(100vh - 50px);overflow:auto;padding:8px 8px 40px 20px;box-sizing:border-box;font-size:14px}
#side h2{font-size:.8rem;text-transform:uppercase;letter-spacing:.06em;color:var(--mut);border:0;margin:10px 0 6px}
#side a{display:block;padding:3px 8px;border-left:3px solid transparent;color:var(--fg);text-decoration:none;line-height:1.3}
#side a.l3{padding-left:20px;font-size:13px;color:var(--mut)}
#side a:hover{background:var(--code)}#side a.on{border-left-color:var(--acc);background:var(--code);color:var(--fg);font-weight:600}
main{flex:1;min-width:0;max-width:920px;padding:8px 24px 64px}
a{color:var(--acc)}h1{font-size:2rem}h2{margin-top:2.2em;border-bottom:1px solid var(--ln);padding-bottom:.2em}h3{margin-top:1.6em}
img{max-width:100%;height:auto;border:1px solid var(--ln);border-radius:6px}img[width]{border:0;vertical-align:middle}
table{border-collapse:collapse;width:100%;font-size:14.5px;margin:1em 0}
th,td{border:1px solid var(--ln);padding:6px 9px;text-align:left;vertical-align:top}th{background:var(--code)}
code{background:var(--code);padding:1px 5px;border-radius:4px;font-size:.92em}
pre{background:var(--code);padding:12px;border-radius:6px;overflow:auto}pre code{padding:0;background:none}
blockquote{margin:1em 0;padding:.2em 1em;border-left:4px solid var(--ln);color:var(--mut)}
mark{background:var(--hit);color:inherit;border-radius:2px}mark.cur{background:var(--cur);outline:2px solid var(--cur)}
@media(max-width:900px){#tocBtn{display:inline-block}.bar{flex-wrap:wrap;gap:8px}.sbox{order:3;flex:1 0 100%;max-width:none}
#side{display:none;position:fixed;top:0;bottom:0;left:0;z-index:4;width:min(320px,85vw);max-height:none;background:var(--bg);border-right:1px solid var(--ln);padding-top:112px}
body.toc #side{display:block}main{padding:8px 16px 48px}}
@media print{:root{--bg:#fff;--fg:#000;--mut:#333;--ln:#bbb;--acc:#000;--code:#f2f2f2}.bar,#side{display:none!important}.wrap{display:block;max-width:none}main{max-width:none;padding:0}
body{font-size:11pt}h2,h3{break-after:avoid}img,table,pre,tr{break-inside:avoid}a{text-decoration:none}img{max-height:230mm}mark{background:none;outline:0}}"#;

const JS: &str = r#"(function(){
var doc=document.getElementById('doc'),q=document.getElementById('q'),res=document.getElementById('res'),cnt=document.getElementById('cnt'),
body=document.body,NONE=body.dataset.none,OF=body.dataset.count,secs=[],marks=[],cur=-1,timer=null;
var heads=[].slice.call(doc.querySelectorAll('h1,h2,h3'));
/* index: one entry per heading, with the text up to the next heading (built once, no requests) */
heads.forEach(function(h,i){var t=[],n=h.nextElementSibling,nx=heads[i+1];
 while(n&&n!==nx&&!/^H[123]$/.test(n.tagName)){t.push(n.textContent);n=n.nextElementSibling}
 secs.push({el:h,title:h.textContent,text:t.join(' ').replace(/\s+/g,' ')})});
function words(v){return v.toLowerCase().split(/\s+/).filter(Boolean)}
function clearMarks(){marks.forEach(function(m){var p=m.parentNode;if(!p)return;p.replaceChild(document.createTextNode(m.textContent),m);p.normalize()});marks=[];cur=-1}
function esc(s){return s.replace(/[&<>"]/g,function(c){return{'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;'}[c]})}
function highlight(ws){clearMarks();if(!ws.length)return;
 var re=new RegExp('('+ws.map(function(w){return w.replace(/[.*+?^${}()|[\]\\]/g,'\\$&')}).join('|')+')','gi'),
 tw=document.createTreeWalker(doc,NodeFilter.SHOW_TEXT,null),nodes=[],n;
 while((n=tw.nextNode())){if(/^(SCRIPT|STYLE)$/.test(n.parentNode.tagName))continue;re.lastIndex=0;if(re.test(n.nodeValue))nodes.push(n)}
 nodes.forEach(function(t){var f=document.createDocumentFragment(),s=t.nodeValue,last=0,m;re.lastIndex=0;
  while((m=re.exec(s))){if(m[0]==='')break;f.appendChild(document.createTextNode(s.slice(last,m.index)));
   var k=document.createElement('mark');k.textContent=m[0];f.appendChild(k);marks.push(k);last=m.index+m[0].length}
  f.appendChild(document.createTextNode(s.slice(last)));t.parentNode.replaceChild(f,t)})}
function show(i){if(!marks.length){cnt.textContent='';return}
 if(cur>=0&&marks[cur])marks[cur].classList.remove('cur');cur=(i+marks.length)%marks.length;
 var m=marks[cur];m.classList.add('cur');m.scrollIntoView({block:'center'});cnt.textContent=(cur+1)+' '+OF+' '+marks.length}
function snippet(text,ws){var l=text.toLowerCase(),p=-1;ws.forEach(function(w){var k=l.indexOf(w);if(k>=0&&(p<0||k<p))p=k});
 if(p<0)return esc(text.slice(0,110));var a=Math.max(0,p-45),e=Math.min(text.length,p+90);
 var s=esc((a>0?'… ':'')+text.slice(a,e)+(e<text.length?' …':''));
 ws.forEach(function(w){s=s.replace(new RegExp('('+esc(w).replace(/[.*+?^${}()|[\]\\]/g,'\\$&')+')','ig'),'<mark>$1</mark>')});return s}
function search(){var ws=words(q.value);highlight(ws);res.innerHTML='';
 if(!ws.length){res.hidden=true;cnt.textContent='';return}
 var hits=secs.filter(function(s){var h=(s.title+' '+s.text).toLowerCase();return ws.every(function(w){return h.indexOf(w)>=0})});
 if(!hits.length){res.innerHTML='<div class="none">'+esc(NONE)+'</div>';res.hidden=false;cnt.textContent='0';return}
 hits.slice(0,40).forEach(function(s){var a=document.createElement('a');a.href='#'+s.el.id;
  a.innerHTML='<b>'+esc(s.title)+'</b><span>'+snippet(s.text,ws)+'</span>';
  a.addEventListener('click',function(e){e.preventDefault();res.hidden=true;go(s)});res.appendChild(a)});
 res.hidden=false;cnt.textContent=marks.length?marks.length+'':'0'}
function go(s){var i=marks.findIndex(function(m){return s.el.compareDocumentPosition(m)&4&&!(heads[secs.indexOf(s)+1]&&heads[secs.indexOf(s)+1].compareDocumentPosition(m)&2)});
 if(i>=0)show(i);else s.el.scrollIntoView()}
function clear(){q.value='';clearMarks();res.hidden=true;res.innerHTML='';cnt.textContent=''}
q.addEventListener('input',function(){clearTimeout(timer);timer=setTimeout(search,120)});
q.addEventListener('keydown',function(e){
 if(e.key==='Enter'){e.preventDefault();if(timer){clearTimeout(timer);timer=null;search()}res.hidden=true;show(e.shiftKey?cur-1:cur+1)}
 else if(e.key==='Escape'){clear();q.blur()}});
document.getElementById('next').addEventListener('click',function(){res.hidden=true;show(cur+1)});
document.getElementById('prev').addEventListener('click',function(){res.hidden=true;show(cur-1)});
document.addEventListener('keydown',function(e){
 if(e.key==='/'&&!e.ctrlKey&&!e.metaKey&&!e.altKey&&!/^(INPUT|TEXTAREA)$/.test((document.activeElement||{}).tagName)){e.preventDefault();q.focus();q.select()}
 else if(e.key==='Escape'&&q.value){clear()}});
document.addEventListener('click',function(e){if(!res.contains(e.target)&&e.target!==q)res.hidden=true});
q.addEventListener('focus',function(){if(res.innerHTML)res.hidden=false});
/* contents: a drawer on narrow screens, the current section stays marked while scrolling */
var tb=document.getElementById('tocBtn');
tb.addEventListener('click',function(){var o=body.classList.toggle('toc');tb.setAttribute('aria-expanded',String(o))});
var links=[].slice.call(document.querySelectorAll('#side a'));
document.addEventListener('click',function(e){if(body.classList.contains('toc')&&!e.target.closest('#side,#tocBtn')){body.classList.remove('toc');tb.setAttribute('aria-expanded','false')}});
links.forEach(function(a){a.addEventListener('click',function(){body.classList.remove('toc');tb.setAttribute('aria-expanded','false')})});
var byId={};links.forEach(function(a){byId[a.getAttribute('href').slice(1)]=a});
var tick=false;function spy(){tick=false;var best=null;
 heads.forEach(function(h){if(byId[h.id]&&h.getBoundingClientRect().top<=90)best=h});
 links.forEach(function(a){a.classList.remove('on')});
 if(best){var a=byId[best.id];a.classList.add('on');var sd=document.getElementById('side');
  if(sd.scrollHeight>sd.clientHeight){var r=a.getBoundingClientRect(),sr=sd.getBoundingClientRect();if(r.top<sr.top||r.bottom>sr.bottom)sd.scrollTop+=r.top-sr.top-80}}}
window.addEventListener('scroll',function(){if(!tick){tick=true;requestAnimationFrame(spy)}},{passive:true});spy();
})();"#;

/// The three read-only routes on the web port.
pub fn routes<S: Clone + Send + Sync + 'static>() -> Router<S> {
    Router::new()
        .route("/manual", get(page))
        .route("/manual.md", get(markdown))
        .route("/manual/img/{dir}/{file}", get(image))
}

/// `GET /manual?lang=en|de`
pub async fn page(Query(q): Query<LangQuery>) -> Response {
    let de = is_de(&q);
    let html = render(if de { MANUAL_DE } else { MANUAL_EN }, de);
    (
        [
            (header::CONTENT_TYPE, "text/html; charset=utf-8"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        html,
    )
        .into_response()
}

/// `GET /manual.md?lang=en|de`
pub async fn markdown(Query(q): Query<LangQuery>) -> Response {
    let text = if is_de(&q) { MANUAL_DE } else { MANUAL_EN };
    (
        [
            (header::CONTENT_TYPE, "text/markdown; charset=utf-8"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        text,
    )
        .into_response()
}

/// `GET /manual/img/{dir}/{file}`
pub async fn image(
    axum::extract::Path((dir, file)): axum::extract::Path<(String, String)>,
) -> Response {
    let key = format!("{dir}/{file}");
    match IMAGES.iter().find(|(p, _, _)| *p == key) {
        Some((_, ct, bytes)) => (
            [
                (header::CONTENT_TYPE, *ct),
                (header::CACHE_CONTROL, "public, max-age=3600"),
            ],
            *bytes,
        )
            .into_response(),
        None => axum::http::StatusCode::NOT_FOUND.into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_languages_render_with_headings_and_contents() {
        for (md, de) in [(MANUAL_EN, false), (MANUAL_DE, true)] {
            let h = render(md, de);
            assert!(h.contains("<h1 id="), "heading ids");
            assert!(h.contains("<aside id=\"side\">") && h.contains("class=\"l2\" href=\"#"));
            assert!(h.contains("id=\"q\""));
            assert!(h.contains("<table>"));
            assert!(!h.contains("src=\"screenshots/") && !h.contains("src=\"icons/"));
        }
        assert!(render(MANUAL_DE, true).contains("lang=\"de\""));
    }

    #[test]
    fn every_image_of_the_manuals_is_built_in() {
        for md in [MANUAL_EN, MANUAL_DE] {
            let h = render(md, false);
            for part in h.split("src=\"/manual/img/").skip(1) {
                let p = part.split('"').next().unwrap();
                assert!(IMAGES.iter().any(|(k, _, _)| *k == p), "missing image {p}");
            }
        }
    }

    #[test]
    fn slugs_are_plain() {
        assert_eq!(slug("Header (left bar)"), "header-left-bar");
    }
}

#[cfg(test)]
mod route_tests {
    use super::*;
    use axum::body::Body;
    use axum::http::header;
    use axum::http::Request;
    use tower::ServiceExt;

    async fn get_text(app: &Router, uri: &str) -> (u16, String, String) {
        let r = app
            .clone()
            .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
            .await
            .unwrap();
        let st = r.status().as_u16();
        let ct = r
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string();
        let b = axum::body::to_bytes(r.into_body(), 16 << 20).await.unwrap();
        (st, ct, String::from_utf8_lossy(&b).into_owned())
    }

    #[tokio::test]
    async fn the_manual_is_served_in_both_languages() {
        let app: Router = routes();
        let (st, ct, body) = get_text(&app, "/manual?lang=en").await;
        assert_eq!(st, 200);
        assert!(ct.starts_with("text/html"));
        assert!(body.contains("Manual: symbols and colours"));
        let (st, _, body) = get_text(&app, "/manual?lang=de").await;
        assert_eq!(st, 200);
        assert!(body.contains("lang=\"de\""));
        let (st, ct, body) = get_text(&app, "/manual.md?lang=de").await;
        assert_eq!(st, 200);
        assert!(ct.starts_with("text/markdown"));
        assert!(body.starts_with("# "));
        let (st, ct, _) = get_text(&app, "/manual/img/screenshots/page-cuelist.png").await;
        assert_eq!((st, ct.as_str()), (200, "image/png"));
        assert_eq!(
            get_text(&app, "/manual/img/screenshots/none.png").await.0,
            404
        );
    }
}
