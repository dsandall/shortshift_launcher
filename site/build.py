#!/usr/bin/env python3
"""site/build.py OUT: the public landing page (doubularity.dev/shortshift/) and the user
guides rendered as HTML, from this checkout. Run at each release.
Needs python3-markdown; python3-pygments colours the guides' source blocks (optional). Internal design notes are linked on GitHub, not rendered."""
import html, os, pathlib, posixpath, re, shutil, sys, tomllib
import markdown

ROOT = pathlib.Path(__file__).resolve().parent.parent
OUT = pathlib.Path(sys.argv[1] if len(sys.argv) > 1 else ROOT / "site/out")
GH = "https://github.com/dsandall/shortshift_launcher"
RELEASES = "https://github.com/dsandall/shortshift_launcher/releases"
DL = f"{RELEASES}/latest/download"
IMAGES = f"{RELEASES}/download/images"
SITE = "https://shortshift.doubularity.dev"   # the site; curl and PowerShell get the installers at its root
VERSION = re.search(r'^version = "([^"]+)"', (ROOT / "crates/launcher_cli/Cargo.toml").read_text(), re.M).group(1)

# the user guides, rendered; (source, page, title, one line)
GUIDES = [
    ("guides/setup.md", "setup.html", "1 · Setup", "Install shortshift, the toolchain, an editor and the examples."),
    ("guides/example-rca.md", "example-rca.html", "2 · The 4-bit adder", "Simulate, build and flash the example on a Basys3."),
    ("guides/new-project.md", "new-project.html", "3 · Your own project", "Make a project from scratch, file by file, and put it in git."),
    ("THIRD_PARTY.md", "third-party.html", "Third-party code and tools", "Who wrote what shortshift ships, and under which license."),
]
PAGE_OF = {src: page for src, page, _, _ in GUIDES}

CSS = """
:root{--fabric:url("data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' width='160' height='160'><g stroke='%23ffffff' stroke-opacity='.06' fill='none'><path d='M0 40H160M0 120H160M40 0V160M120 0V160'/><path d='M0 44H160M0 116H160M44 0V160M116 0V160' stroke-opacity='.035'/></g><g fill='%23ffffff' fill-opacity='.045'><rect x='62' y='62' width='36' height='36' rx='3'/><rect x='-18' y='-18' width='36' height='36' rx='3'/><rect x='142' y='-18' width='36' height='36' rx='3'/><rect x='-18' y='142' width='36' height='36' rx='3'/><rect x='142' y='142' width='36' height='36' rx='3'/></g><g fill='%23ffffff' fill-opacity='.16'><circle cx='40' cy='40' r='2'/><circle cx='120' cy='40' r='2'/><circle cx='40' cy='120' r='2'/><circle cx='120' cy='120' r='2'/></g><path d='M18 40H40V80H62M98 80H120V120H160' stroke='%23e0562a' stroke-opacity='.32' stroke-width='1.4' fill='none'/><circle cx='40' cy='40' r='2.6' fill='%23e0562a' fill-opacity='.5'/><circle cx='120' cy='120' r='2.6' fill='%23e0562a' fill-opacity='.5'/></svg>");--o:#e0562a;--ink:#1d1d1f;--mute:#5f6368;--line:#e4e4e7;--bg:#fff;--soft:#f6f6f7;--code:#16181d}@media(prefers-color-scheme:dark){:root{--ink:#ececee;--mute:#a0a3a8;--line:#2c2e33;--bg:#111214;--soft:#1a1b1e;--code:#0b0c0e}}
*{box-sizing:border-box}body{margin:0;font:16px/1.55 system-ui,-apple-system,"Segoe UI",sans-serif;color:var(--ink);background:var(--bg)}
a{color:var(--o)}main{max-width:900px;margin:0 auto;padding:28px 22px 60px}
header.top{display:flex;align-items:center;gap:14px;padding:14px 22px;border-bottom:1px solid var(--line)}
header.top img{height:34px}header.top nav{margin-left:auto;display:flex;gap:18px;font-size:15px}header.top nav a{color:var(--ink);text-decoration:none;font:600 15px/1 ui-monospace,"Adwaita Mono","JetBrains Mono",SFMono-Regular,Menlo,Consolas,monospace;letter-spacing:-.02em}header.top nav a:hover{color:var(--o)}
h1{font-size:34px;line-height:1.2;margin:22px 0 6px}h2{font-size:22px;margin:38px 0 10px;padding-top:6px;border-top:1px solid var(--line)}h3{font-size:17px;margin:22px 0 6px}
.lede{font-size:19px;color:var(--mute);margin:0 0 18px}.lede.pts{padding-left:1.2em;margin:-12px 0 14px}.lede.pts li{margin:2px 0}.lede.pts li::marker{color:var(--o)}.ver{display:inline-block;font-size:13px;color:var(--mute);border:1px solid var(--line);border-radius:99px;padding:1px 10px;margin-left:6px;vertical-align:middle}
.card{border:1px solid var(--line);border-radius:12px;padding:16px 18px;margin:12px 0;background:var(--soft)}
.card h3{margin-top:0}.cmd{position:relative;display:flex;align-items:baseline;background:var(--code);border-radius:8px;overflow:hidden;margin:8px 0;cursor:pointer;outline:0}
.cmd .ps:empty{padding-right:4px}.cmd .ps{color:#7ee787;font-weight:600;padding:11px 0 11px 14px;font:14px ui-monospace,SFMono-Regular,Menlo,monospace;user-select:none;white-space:nowrap}
.cmd code{flex:1;color:#e8e8e8;padding:11px 74px 11px 10px;font:14px ui-monospace,SFMono-Regular,Menlo,monospace;overflow-x:auto;white-space:nowrap}
.cmd .cur{display:inline-block;width:.55em;height:1.15em;margin-left:.35em;vertical-align:-.22em;background:#d4d4d8;animation:soft 1.6s ease-in-out infinite}@keyframes soft{0%,100%{opacity:.85}50%{opacity:.15}}@media(prefers-reduced-motion:reduce){.cmd .cur{animation:none;opacity:.6}}
.cmd.cblock{display:block;background:none;margin:12px 0;overflow:visible}.cmd.cblock pre{margin:0}.cmd.cblock .cp{top:9px;transform:none}
.cmd .cp{position:absolute;right:8px;top:50%;transform:translateY(-50%);background:#2b2e35;color:#e8e8e8;font:600 12px system-ui;padding:4px 9px;border-radius:6px;opacity:0;transition:opacity .15s,background .15s;pointer-events:none}
.cmd:hover .cp,.cmd:focus-visible .cp,.cmd.ok .cp{opacity:1}.cmd.ok .cp{background:var(--o);color:#fff}.cmd:hover,.cmd:focus-visible{box-shadow:0 0 0 1px var(--o)!important}@media(hover:none){.cmd .cp{opacity:1}}
.grid{display:grid;grid-template-columns:repeat(auto-fit,minmax(250px,1fr));gap:12px}
.grid a.card{display:block;color:var(--ink);text-decoration:none}.grid a.card:hover{border-color:var(--o)}.grid a.card p{margin:4px 0 0;color:var(--mute);font-size:14px}
pre{background:var(--code);color:#e8e8e8;padding:12px 14px;border-radius:8px;overflow-x:auto;font:14px/1.45 ui-monospace,SFMono-Regular,Menlo,monospace}
code{font-family:ui-monospace,SFMono-Regular,Menlo,monospace;font-size:.92em}p code,li code,td code{background:var(--soft);border:1px solid var(--line);border-radius:4px;padding:0 4px}
table{border-collapse:collapse;width:100%;font-size:15px;margin:10px 0}th,td{border-bottom:1px solid var(--line);padding:7px 8px;text-align:left;vertical-align:top}.small{font-size:14px;color:var(--mute)}footer{border-top:1px solid var(--line);padding:18px 22px;font-size:14px;color:var(--mute);text-align:center}
main>h2:first-child{border-top:0;margin-top:6px}.appendix li{margin:3px 0}.appendix ul{padding-left:20px}
.hero{position:relative;color:#f4f4f5;background-color:#121317;background-image:linear-gradient(90deg,rgba(18,19,23,0) 0%,rgba(18,19,23,.78) 22%,rgba(18,19,23,.78) 78%,rgba(18,19,23,0) 100%),var(--fabric),radial-gradient(ellipse at 20% 0%,rgba(224,86,42,.28),transparent 60%),radial-gradient(ellipse at 90% 100%,rgba(224,86,42,.14),transparent 55%);border-bottom:1px solid #2a2c31}
.hero .in{max-width:900px;margin:0 auto;padding:54px 22px 46px}.hero h1{color:#fff;margin-top:0;font-size:40px}.hero .lede{color:#c9cbd1}.hero .ver{color:#c9cbd1;border-color:#3a3d44}
.hero .cmd code,.install-block .cmd code{background:none;border:0;border-radius:0}.install-block{background:#121317;border:1px solid #2a2c31;border-radius:12px;padding:6px 16px 8px;margin:12px 0;color:#f4f4f5}.hero .cmd{box-shadow:0 0 0 1px #33363d,0 8px 30px rgba(0,0,0,.35)}
.os{display:flex;justify-content:center;gap:22px;margin:22px 0 30px}.os button{display:flex;align-items:center;justify-content:center;width:52px;height:52px;border:0;background:none;color:#fff;opacity:.4;padding:0;cursor:pointer;transition:opacity .15s}.os button:hover{opacity:.75}
.os .osb{position:relative;display:flex}.os button>svg{width:38px;height:38px;fill:currentColor}.os .distros{position:absolute;top:calc(100% + 4px);left:50%;transform:translateX(-50%);display:flex;gap:7px;opacity:0;transition:opacity .2s;pointer-events:none}.os button[aria-selected=true]+.distros{opacity:.95}.os .distros svg{width:14px;height:14px}.os button[aria-selected=true]{opacity:1}
.ospanels.flow{display:block}.ospanels.flow .ospanel{display:none}.ospanels.flow .ospanel.on{display:block}.guide-os .os button{color:var(--ink)}.guide-os .os{margin:18px 0 26px}
.ospanels{display:grid}.ospanel{grid-area:1/1;visibility:hidden}.ospanel.on{visibility:visible}.ospanel p{margin:6px 0}.hero .small{color:#9a9da4}.hero code{background:rgba(255,255,255,.08);border-color:#3a3d44;color:#e8e8e8}@media(max-width:620px){.hero h1{font-size:30px}.hero .in{padding:34px 18px 30px}}@media(max-width:620px){header.top{flex-wrap:wrap;gap:8px 14px}header.top nav{margin-left:0;width:100%;gap:14px;font-size:14px}h1{font-size:28px}}
.demo{position:relative;border:1px solid var(--line);border-radius:10px;padding:12px;background:var(--soft);margin:14px 0;cursor:pointer;outline:0;transition:border-color .15s}.demo:hover,.demo:focus-visible{border-color:var(--o)}
.demo .dl{margin:0 0 8px 2px}.demo .dl b{font-size:17px}.demo .dl p{display:inline;margin:0 0 0 10px;font-size:14px;color:var(--mute)}@media(min-width:1240px){.demo .dl{position:absolute;right:100%;top:14px;width:170px;margin:0 22px 0 0;text-align:right}.demo .dl b{display:block;font-size:19px}.demo .dl p{display:block;margin:2px 0 0}.demo:hover .dl b,.demo:focus-visible .dl b{color:var(--o)}}
.term{margin:0;background:#0b0c0e;color:#d4d4d8;border-radius:8px;padding:10px 12px;font:12.5px/1.5 ui-monospace,SFMono-Regular,Menlo,monospace;white-space:pre;overflow:hidden;min-height:9.6em;box-shadow:inset 0 0 0 1px #24262b}
pre.term.g{min-height:0}.gdemo{border:0;padding:0;background:none;margin:12px 0;position:relative}.gdemo:hover,.gdemo:focus-visible{border:0}.gdemo:hover pre,.gdemo:focus-visible pre{box-shadow:inset 0 0 0 1px var(--o)}.gdemo:not(.fin)::after{content:"▶ click to run";position:absolute;top:8px;right:10px;font:600 12px system-ui;color:#c9cbd1;background:#2b2e35;padding:3px 8px;border-radius:6px;opacity:.8}.term .ent{color:var(--o);opacity:.9;font:600 1.1em/1 system-ui,"Segoe UI Symbol","Noto Sans Symbols 2",sans-serif;vertical-align:-.05em}.term .pr{color:#7ee787}.term .cw{color:#79c0ff}.term .d{color:#7d8590}.term .b{color:#f4f4f5;font-weight:700}.term .g{color:#3fb950}.term .c{color:#58c4dc}.term .y{color:#e3b341}.term .k{display:inline-block;width:.55em;height:1.1em;vertical-align:-.2em;background:#d4d4d8;animation:blink 1s steps(1) infinite}@keyframes blink{50%{opacity:0}}
.demo .out{margin-top:8px;display:flex;flex-wrap:wrap;gap:6px 10px}.demo .out>*{display:none}.demo .out>.shown{display:inline-flex;animation:rise .35s ease-out}.demo .out>.board.shown,.demo .out>.shot.shown{display:block}@keyframes rise{from{opacity:0;transform:translateY(4px)}}
.chip{font-size:13px;color:var(--mute);display:inline-flex;align-items:center;gap:6px}.chip .ar{color:var(--o);font-weight:700}.board-demo{text-align:center;margin:12px 0}.board-demo .board{max-width:420px}.board-demo .small{margin:4px 0 0}
.agent{background:#2a1a12;border:1px solid var(--o);border-radius:10px;padding:12px 16px;margin:14px 0 6px;color:#f4f4f5;font-size:15px}.agent b{color:#ffb28f}.agent .cmd{margin:10px 0 2px}.agent .cmd code{background:none;border:0}
h2.osh{display:flex;align-items:center;gap:10px}h2.osh .osi svg{width:26px;height:26px;fill:currentColor;display:block}h2.osh .distros{display:inline-flex;gap:6px;margin-left:6px}h2.osh .distros svg{width:16px;height:16px}
.pn{display:inline-block;border:1px solid var(--o);color:var(--ink);text-decoration:none;font-weight:600;padding:8px 14px;border-radius:8px}.pn:hover{background:var(--o);color:#fff}.pn.prev{margin:4px 0 -6px;font-size:14px;padding:5px 12px}.pnrow{text-align:right;margin:34px 0 8px}
.pf{display:inline-flex;align-items:center;gap:4px;border:1px solid var(--line);background:var(--soft);border-radius:99px;padding:1px 9px 1px 7px;font-size:.82em;font-weight:600;line-height:1.5;vertical-align:.08em;margin-right:4px;white-space:nowrap}.pf svg{width:1.05em;height:1.05em;fill:currentColor}.pf span{margin-left:2px}
.file{position:relative;margin:14px 0;border:1px solid #34373e;border-radius:8px 0 8px 8px;background:#1e1e1e;overflow:hidden}.file::after{content:"";position:absolute;top:-1px;right:-1px;width:18px;height:18px;background:linear-gradient(225deg,var(--bg) 50%,#3a3d44 50%,#2b2e35);border-bottom-left-radius:3px}.file .fname{display:flex;align-items:center;gap:7px;padding:7px 30px 6px 12px;border-bottom:1px solid #2b2e35;background:#252526;color:#c9cbd1;font:13px ui-monospace,SFMono-Regular,Menlo,monospace}.file .fname .doc{width:12px;height:15px;fill:#2b2e35;stroke:var(--o);stroke-width:1.4;stroke-linejoin:round}.file .fname .doc .fold{fill:none}.file pre{margin:0;border:0;border-radius:0;background:#1e1e1e;color:#d4d4d4}
pre.src{background:#1e1e1e;color:#d4d4d4;border:1px solid #2b2b2b}pre.src .k,pre.src .kd,pre.src .kn,pre.src .kr{color:#569cd6}pre.src .kt{color:#4ec9b0}pre.src .s,pre.src .s1,pre.src .s2,pre.src .sb{color:#ce9178}pre.src .m,pre.src .mi,pre.src .mb,pre.src .mh,pre.src .mf{color:#b5cea8}pre.src .c,pre.src .c1,pre.src .cm,pre.src .ch,pre.src .cp{color:#6a9955}pre.src .cp{color:#c586c0}pre.src .n,pre.src .nv,pre.src .na{color:#9cdcfe}pre.src .nf,pre.src .nb{color:#dcdcaa}pre.src .o,pre.src .p{color:#d4d4d4}pre.src .nt{color:#569cd6}pre.src .err{color:inherit;border:0}
ul.facts{padding-left:1.2em;margin:10px 0 18px}ul.facts li{margin:4px 0}ul.facts li::marker{color:var(--o)}
img{max-width:100%;height:auto}main table{display:block;overflow-x:auto}table.bo td.u{word-break:break-all}
.cmd code{min-width:0}.cmd .ps{flex:none}
@media(max-width:620px){.either{flex-direction:column;align-items:stretch}div.either>.cmd{flex:none}.either .or{text-align:center}.cmd code{white-space:pre-wrap;word-break:break-all;padding-right:12px}.cmd .cp{display:none}
 .gdemo:not(.fin)::after{position:static;display:inline-block;margin-top:6px}.term{font-size:11px}}
.demo:not(.gdemo):not(.fin)::after{content:"▶ hover or tap to run";position:absolute;right:18px;top:18px;font:600 12px system-ui;color:#c9cbd1;background:#2b2e35;padding:3px 8px;border-radius:6px;opacity:.8}.demo:not(.gdemo){position:relative}
.chip .doc{width:13px;height:16px;flex:none;fill:#2b2e35;stroke:var(--o);stroke-width:1.4;stroke-linejoin:round}.chip .doc .fold{fill:none}.demo .out .board{flex:0 0 100%;display:block;margin:6px auto 0}
.chip code{background:var(--bg);border:1px solid var(--line);border-radius:5px;padding:1px 6px;color:var(--ink)}
.board{width:100%;max-width:340px;margin-top:4px}.board .pcb{fill:#1d2c46;stroke:#455875;stroke-width:1.5}.board .hole{fill:#0e1424;stroke:#a49b79;stroke-width:2}.board .trace{fill:none;stroke:#304560;stroke-width:.8}.board .silk{fill:none;stroke:#8193a7;stroke-width:.6}.board .pin{stroke:#9ca6b2;stroke-width:2;stroke-linecap:round}.board .chip{fill:#20252d;stroke:#525b68;stroke-width:.7}.board .lid{fill:#2b323c}.board .dot{fill:#9aa5b3}.board .chipt{fill:#b8c2cf;font:600 9px ui-monospace,monospace;text-anchor:middle;letter-spacing:.06em}.board .chipt.s{font-size:5px;font-weight:400}.board .donet{fill:#c9d4e2;font:600 7px system-ui,sans-serif;letter-spacing:.06em}.board .brand{fill:#d3deea;font:600 11px system-ui,sans-serif;letter-spacing:.04em}.board .dig{fill:#111821;stroke:#57667a;stroke-width:.7}.board .seg{stroke:#35333b;stroke-width:1.5;stroke-linecap:round;fill:none}.board .metal{fill:#8e9aaa;stroke:#c0c9d4;stroke-width:.7}.board .socket{fill:#101722;stroke:#5a697b;stroke-width:.6}.board .pad{fill:#b2a27a}.board .swb{fill:#c1c9d3;stroke:#e0e6ed;stroke-width:.5}.board .slot{fill:#354152}.board .knob{fill:#738297;stroke:#e0e6ed;stroke-width:.6;transition:transform .18s}.board .sw.up .knob{transform:translateY(-10px)}.board .led{fill:#263b30;stroke:#63806d;stroke-width:.7;transition:fill .12s}.board .led.on{fill:#57ff7a;filter:drop-shadow(0 0 4px #57ff7a)}.board .done{fill:#263953;stroke:#73879e;stroke-width:.6;transition:fill .2s}.board .done.on{fill:#3d8bff;filter:drop-shadow(0 0 5px #3d8bff)}
.shot{width:100%;max-width:620px;border-radius:8px;border:1px solid var(--line);margin-top:4px}@media(max-width:700px){.term{font-size:11px}}
table.bo{margin:18px 0}table.bo th,table.bo td{padding:7px 10px}table.bo thead th{font-size:12.5px;text-transform:uppercase;letter-spacing:.06em;color:var(--mute);font-weight:600}table.bo tr.stage th{padding-top:20px;font-size:13px;text-transform:uppercase;letter-spacing:.06em;color:var(--o);border-bottom:1px solid var(--line)}table.bo td.n{font-weight:600}table.bo td.y,table.bo td.l{color:var(--mute);font-size:14px;white-space:nowrap}table.bo td.u{font:13.5px ui-monospace,SFMono-Regular,Menlo,monospace}table.bo td.u a{color:var(--ink);text-decoration:none}table.bo td.u a:hover{color:var(--o)}@media(max-width:700px){table.bo td.l,table.bo th:nth-child(3){display:none}}
h2.tag{font-size:30px;letter-spacing:-.01em}
.either{position:relative;display:flex;align-items:center;gap:14px;flex-wrap:wrap}.either .cmd{flex:1 1 380px;margin:8px 0}.either .or{color:#9a9da4;font-size:14px;text-transform:uppercase;letter-spacing:.08em}.either .btn2{white-space:nowrap}
.dlcard{position:absolute;z-index:5;right:0;top:calc(100% + 8px);width:min(520px,100%);background:#2a1a12;border:1px solid var(--o);border-radius:10px;padding:14px 38px 12px 16px;color:#f4f4f5;box-shadow:0 12px 40px rgba(0,0,0,.55),0 0 0 4px rgba(224,86,42,.15);animation:rise .3s ease-out}.dlcard b{color:#ffb28f;font-size:16px}.dlcard ol{margin:6px 0 0;padding-left:20px;font-size:14.5px}.dlcard li{margin:3px 0}.dlcard code{background:rgba(255,255,255,.08);border:1px solid #5a3a2a;border-radius:4px;padding:0 4px;color:#f4f4f5;font-size:13px;overflow-wrap:anywhere}.dlcard em{font-style:normal;font-weight:600;color:#fff}.dlcard .x{position:absolute;top:6px;right:8px;border:0;background:none;color:#c9cbd1;font-size:20px;cursor:pointer}
.dd{position:relative}.dd summary{list-style:none;cursor:pointer}.dd summary::-webkit-details-marker{display:none}.dd .car{color:var(--o);margin-left:4px}.dd .menu{position:absolute;z-index:6;right:0;top:calc(100% + 6px);min-width:100%;background:#1b1c20;border:1px solid #3a3d44;border-radius:8px;padding:4px;box-shadow:0 10px 30px rgba(0,0,0,.5)}.dd .menu a{display:block;padding:8px 12px;border-radius:6px;color:#e8e8e8;text-decoration:none;white-space:nowrap;font-size:14.5px}.dd .menu a:hover{background:#2a2d33;color:#fff}
.btn2{display:inline-block;border:1px solid #3a3d44;color:#e8e8e8;text-decoration:none;font-weight:600;padding:9px 15px;border-radius:8px;margin:6px 0}.btn2:hover{border-color:var(--o)}"""
DEMO_JS = r"""(function(){var ENT=' <span class="ent" title="Enter">↵</span>',SLOW=1.8,rm=matchMedia('(prefers-reduced-motion: reduce)').matches,S='⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏',PR=function(c){return '<span class="cw">'+c+'</span> <span class="pr">$</span> '},K='<span class="k"></span>',cur=null;
function esc(s){return s.replace(/&/g,'&amp;').replace(/</g,'&lt;')}
function fmt(s){s=esc(s);return s.replace(/^\[(\w+)\]/,'<span class="d">[$1]</span>').replace(/\|([^|]*)\|/g,'<span class="b">$1</span>').replace(/~([^~]*)~/g,'<span class="g">$1</span>').replace(/\^([^^]*)\^/g,'<span class="c">$1</span>').replace(/\[\((.*)\)$/,'<span class="d">($1)</span>')}
function bar(p){var n=Math.round(p*32);return '['+'='.repeat(n)+' '.repeat(32-n)+'] '+(p*100).toFixed(2)+'%'}
function fin(s,P){if(s[0]=='type')return PR(s[3]||'')+esc(s[1])+ENT;return s[0]=='spin'?fmt(s[1])+'<span class="d">'+s[3]+'</span>':s[0]=='bar'?s[1]+bar(1):fmt(s[1])}
// guide pages: the board alone, lit and stepping through sums (A on SW3-0, B on SW7-4)
document.querySelectorAll('.board-demo .board').forEach(function(bd){bd.querySelector('.done').classList.add('on');var seq=[[3,4],[9,6],[15,1],[7,8],[12,12],[5,5]],j=0;function step(){var a=seq[j][0],b=seq[j][1],v=b<<4|a,s=a+b;j=(j+1)%seq.length;bd.querySelectorAll('.sw').forEach(function(e){e.classList.toggle('up',!!(v>>e.dataset.i&1))});bd.querySelectorAll('.led').forEach(function(e){e.classList.toggle('on',!!(s>>e.dataset.i&1))})}step();if(!matchMedia('(prefers-reduced-motion: reduce)').matches)setInterval(step,1600)});
document.querySelectorAll('.demo').forEach(function(d){var P0=PR(d.dataset.cwd||'~/ss-examples/rca'),P=P0,pre=d.querySelector('.term'),cmd=d.dataset.cmd,steps=JSON.parse(d.dataset.steps),timers=[],run=0,seen=0,html,live;
var idle=P+esc(cmd);
function show(c){pre.innerHTML=html+live+(c?K:'')}
function later(f,ms){timers.push(setTimeout(f,ms))}
function every(f,ms){timers.push(setInterval(f,ms))}
// stopping keeps the finished output on screen (no cursor) or resets an unfinished run
function stop(){timers.forEach(function(x){clearTimeout(x);clearInterval(x)});timers=[];if(run==1)pre.innerHTML=idle;else if(run==2)show(false);run=0}
d.stop=stop;
function play(){if(cur==d&&run==1)return;seen=0;if(cur&&cur!=d)cur.stop();stop();cur=d;run=1;d.classList.remove('fin');breset();outs.forEach(function(e){e.classList.remove('shown')});reveal('@start');html='';live='';P=P0;
if(rm){html=P+esc(cmd)+ENT;steps.forEach(function(s){if(s[0]=='type'&&s[3])P=PR(s[3]);html+='\n'+fin(s,P)});if(steps[steps.length-1][0]!='type')html+='\n'+P;run=2;seen=1;d.classList.add('fin');reveal(true);show(true);return}
var t=0;(function type(){html=P+esc(cmd.slice(0,t));show(true);if(t++<cmd.length)later(type,60);else{html=P+esc(cmd)+ENT;show(false);later(function(){next(0)},500)}})();
function next(i){live='';if(i>=steps.length){if(steps[steps.length-1][0]!='type')html+='\n'+P;run=2;seen=1;d.classList.add('fin');reveal(true);brun();show(true);return}var s=steps[i],t0=performance.now();
if(s[0]=='line'){later(function(){html+='\n'+fmt(s[1]);reveal(s[1]);show(false);next(i+1)},s[2]*SLOW);return}
if(s[0]=='type'){later(function(){if(s[3])P=PR(s[3]);var base=html+'\n'+P,k=0;(function ty(){html=base+esc(s[1].slice(0,k));show(true);if(k++<s[1].length)later(ty,60);else{html=base+esc(s[1])+ENT;show(false);later(function(){next(i+1)},400)}})()},s[2]);return}
var k=0;every(function(){var e=performance.now()-t0,p=Math.min(1,e/(s[2]*SLOW));
live='\n'+(s[0]=='spin'?'<span class="y">'+S[k++%10]+'</span> '+fmt(s[1])+'<span class="d">'+(s[4]?p*s[4]:e/1000).toFixed(1)+'s</span>':s[1]+bar(p));show(false);
if(p>=1){timers.forEach(clearInterval);html+='\n'+fin(s,P);reveal(s[1]);next(i+1)}},70)}}
// hover or focus plays a demo until it has run to the end once; after that only a click replays it
function auto(){if(!seen&&!d.dataset.click)play()}var bd=d.querySelector('.board'),bt=[],outs=d.querySelectorAll('.out>[data-when]');function reveal(txt){outs.forEach(function(e){var w=e.dataset.when;if(!e.classList.contains('shown')&&(txt===true||(w==txt)||(w.charAt(0)!='@'&&typeof txt=='string'&&txt.indexOf(w)>=0)))e.classList.add('shown')})}
function breset(){bt.forEach(clearTimeout);bt=[];if(!bd)return;bd.querySelectorAll('.on,.up').forEach(function(e){e.classList.remove('on','up')})}
function brun(){if(!bd)return;var seq=[0x7C,0x7D,0x7E,0x7F,0x80,0x81];bt.push(setTimeout(function(){bd.querySelector('.done').classList.add('on')},150));seq.forEach(function(v,j){bt.push(setTimeout(function(){var s=(v&15)+(v>>4);bd.querySelectorAll('.sw').forEach(function(e){e.classList.toggle('up',!!(v>>e.dataset.i&1))});bd.querySelectorAll('.led').forEach(function(e){e.classList.toggle('on',e.dataset.i<5&&!!(s>>e.dataset.i&1))})},700+j*1000))})}
d.addEventListener('mouseenter',auto);d.addEventListener('focus',auto);d.addEventListener('click',play)})})();"""
JS = """(function(){var t=document.querySelectorAll('.os button');if(!t.length)return;function pick(o){t.forEach(function(b){b.setAttribute('aria-selected',b.dataset.os==o)});document.querySelectorAll('.ospanel').forEach(function(p){p.classList.toggle('on',p.dataset.os==o)})}
var u=navigator.userAgent+' '+((navigator.userAgentData&&navigator.userAgentData.platform)||navigator.platform||'');var o=/windows|win32|win64/i.test(u)?'windows':/macintosh|mac os|iphone|ipad/i.test(u)?'macos':'linux';if(/^#(linux|windows|macos)$/.test(location.hash))o=location.hash.slice(1);pick(o);t.forEach(function(b){b.onclick=function(){pick(b.dataset.os)}})})();// a download button shows its next-steps card (over the page, so nothing below moves)
document.querySelectorAll('.either').forEach(function(w){var c=w.querySelector('.dlcard');if(!c)return;w.querySelectorAll('a.dl').forEach(function(a){a.addEventListener('click',function(){document.querySelectorAll('.dlcard').forEach(function(o){o.hidden=o!==c});var d=a.closest('details');if(d)d.open=false})});c.querySelector('.x').onclick=function(){c.hidden=true}});document.addEventListener('keydown',function(e){if(e.key=='Escape')document.querySelectorAll('.dlcard,.dd').forEach(function(o){if(o.tagName=='DETAILS')o.open=false;else o.hidden=true})});document.addEventListener('click',function(e){document.querySelectorAll('details.dd[open]').forEach(function(d){if(!d.contains(e.target))d.open=false})});
document.querySelectorAll('.cmd').forEach(c=>{var l=c.querySelector('.cp'),h;function cp(){navigator.clipboard.writeText(c.dataset.copy||c.querySelector('code').textContent).then(function(){c.classList.add('ok');l.textContent='Copied';clearTimeout(h);h=setTimeout(function(){c.classList.remove('ok');l.textContent='Copy'},1500)})}c.onclick=cp;c.onkeydown=function(e){if(e.key=='Enter'||e.key==' '){e.preventDefault();cp()}}});"""

def page(title, body, depth=0, hero=""):
    up = "../" * depth
    return f"""<!DOCTYPE html><html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>{html.escape(title)}</title><meta name="description" content="shortshift: build, simulate and flash FPGA designs with one command. One-line install for Linux and Windows.">
<link rel="icon" href="{up}img/favicon.ico"><style>{CSS}</style></head><body>
<header class="top"><a href="{up}index.html"><img src="{up}img/shortshift-lockup.svg" alt="shortshift"></a>
<nav><a href="{up}guides/setup.html">Guides</a><a href="{up}built-on.html">Built On</a><a href="{up}sources.html">Sources</a><a href="{GH}">GitHub</a></nav></header>
{hero}<main>{body}</main><footer>shortshift {VERSION} · MIT · <a href="{GH}">GitHub</a> · <a href="{up}sources.html">All sources</a></footer><script>{JS}{DEMO_JS}</script></body></html>"""

def cmd(text, prompt="$"):
    """A command line with its shell prompt; clicking anywhere on it copies the command."""
    ps = f'<span class="ps" aria-hidden="true">{html.escape(prompt)}</span>' if prompt else '<span class="ps"></span>'
    return (f'<div class="cmd" role="button" tabindex="0" title="Click to copy">{ps}'
            f'<code>{html.escape(text)}<span class="cur" aria-hidden="true"></span></code><span class="cp" aria-live="polite">Copy</span></div>')

def fix_links(md, src=""):
    """Repo-relative links: guides to their pages, images to img/, anything else to GitHub."""
    def sub(m):
        label, target = m.group(1), m.group(2)
        if re.match(r"[a-z]+:", target) or target.startswith("#"):
            return m.group(0)
        path, _, frag = target.partition("#")
        path = posixpath.normpath(posixpath.join(posixpath.dirname(src), path)) if path else path
        frag = f"#{frag}" if frag else ""
        if path in PAGE_OF:
            return f"[{label}]({PAGE_OF[path]}{frag})"
        if path.startswith("assets/"):
            return f"[{label}](../img/{path[len('assets/'):]})"
        kind = "tree" if path.endswith("/") or "." not in path.rsplit("/", 1)[-1] else "blob"
        return f"[{label}]({GH}/{kind}/trunk/{path}{frag})"
    md = re.sub(r"\[([^\]]*)\]\(([^)\s]+)\)", sub, md)
    md = re.sub(r'src="(?:\.\./)?assets/', 'src="../img/', md)
    return md

def gfm_lists(md):
    """GitHub starts a list right after a paragraph line; Python-Markdown needs a blank line
    first. Add it (outside code fences)."""
    out, fence, prev = [], False, ""
    for line in md.splitlines():
        if line.lstrip().startswith("```"):
            fence = not fence
        item = re.match(r"\s*([-*+]|\d+\.)\s", line)
        prev_item = re.match(r"\s*([-*+]|\d+\.)\s", prev)
        if not fence and item and prev.strip() and not prev_item and not prev.lstrip().startswith(("|", "#", ">")):
            out.append("")
        out.append(line)
        prev = line
    return "\n".join(out) + "\n"

DOC_ICON = '<svg class="doc" viewBox="0 0 16 20" aria-hidden="true"><path d="M2 1h8l4 4v14H2z"/><path class="fold" d="M10 1v4h4"/></svg>'

def file_chip(path, what, arrow="→", when=None):
    """A file (or board) a command produces, under its terminal: arrow, document icon for
    paths, the name, what it is. `when`: the printed text that makes it appear."""
    icon = DOC_ICON if "/" in path else ""
    return (f'<span class="chip" data-when="{html.escape(when or path)}"><span class="ar">{arrow}</span>{icon}'
            f'<code>{html.escape(path)}</code> {html.escape(what)}</span>')

def file_card(m):
    """A guide block marked <!-- file: path --> drawn as a file: folded corner, the path on top."""
    name = m.group(1).strip()
    return f'<div class="file"><div class="fname">{DOC_ICON}<span>{html.escape(name)}</span></div>{m.group(2)}</div>'

def highlight(m):
    """Source blocks in the guides, coloured like VSCodium's default dark theme (Dark+ token
    colours) with Pygments. Without Pygments they stay plain."""
    try:
        from pygments import highlight as hl
        from pygments.formatters import HtmlFormatter
        from pygments.lexers import get_lexer_by_name
    except ImportError:
        return m.group(0)
    code = hl(html.unescape(m.group(2)), get_lexer_by_name(m.group(1)), HtmlFormatter(nowrap=True))
    return f'<pre class="src"><code>{code.rstrip()}</code></pre>'

def console_block(m):
    """A ```console block from a guide, drawn like the landing page's terminals: the folder
    and $ in colour, '…' marks skipped output."""
    out = []
    for line in m.group(1).rstrip("\n").split("\n"):
        p = re.match(r"^(~\S*) \$( ?)(.*)$", line)
        ps = re.match(r"^PS(?:>|&gt;) (.*)$", line)   # markdown escapes > as &gt;
        if ps:
            out.append(f'<span class="pr">PS&gt;</span> {ps.group(1)} <span class="ent" title="Enter">↵</span>')
        elif p:
            enter = ' <span class="ent" title="Enter">↵</span>' if p.group(3).strip() else ""   # typed by you, then Enter
            out.append(f'<span class="cw">{p.group(1)}</span> <span class="pr">$</span>{p.group(2)}{p.group(3)}{enter}')
        elif line.strip() == "…":
            out.append('<span class="d">…</span>')
        elif line.startswith("PASS"):
            out.append(f'<span class="g">{line}</span>')
        else:
            line = re.sub(r"\b(build/[\w./-]+)", r'<span class="c">\1</span>', line)
            line = re.sub(r"^\[(\w+)\]( done:?)?", lambda m: f'<span class="d">[{m.group(1)}]</span>' + (f'<span class="g">{m.group(2)}</span>' if m.group(2) else ""), line)
            out.append(line)
    # commands only: click copies them (the install lines' copy, one command per line)
    cmds = [re.sub(r"^(?:~\S* \$|PS&gt;) ?", "", l) for l in m.group(1).rstrip("\n").split("\n")
            if re.match(r"^(?:~\S* \$ ?\S|PS&gt; )", l)]
    copy = html.escape(html.unescape("\n".join(cmds)))
    static = (f'<div class="cmd cblock" role="button" tabindex="0" title="Click to copy" data-copy="{copy}">'
              f'<pre class="term g">' + "\n".join(out) + '</pre><span class="cp" aria-live="polite">Copy</span></div>')
    return guide_demo(m.group(1)) or static

def guide_demo(raw):
    """A guide's ```console block that shows output becomes a click-to-run terminal on the
    landing page's engine: the first command types, its output plays, later commands type
    in their own folder. Blocks of commands only stay static (nothing to play)."""
    import json
    lines = html.unescape(raw).rstrip("\n").split("\n")
    prompt = lambda l: re.match(r"^(~\S*) \$ ?(.*)$", l)
    if not lines or not prompt(lines[0]) or not any(not prompt(l) and not l.startswith("PS>") for l in lines):
        return None
    def fmt(l):   # the demo engine's markup: [tag] dim, ~green~, ^cyan^
        if l.startswith("PASS"):
            return f"~{l}~"
        l = re.sub(r"\b(build/[\w./-]+)", r"^\1^", l)
        return re.sub(r"^\[(\w+)\] (done:?)", r"[\1] ~\2~", l)
    cwd, cmd = prompt(lines[0]).groups()
    steps, here = [], cwd
    for l in lines[1:]:
        p = prompt(l)
        if p and p.group(2):
            steps.append(["type", p.group(2), 700, p.group(1)]); here = p.group(1)
        elif not p:
            steps.append(["line", fmt(l), 380 if l.strip() == "…" else 110])
    first = f'<span class="cw">{html.escape(cwd)}</span> <span class="pr">$</span> {html.escape(cmd)}'
    # the files the output names, popping out as they are printed (as on the landing page)
    kinds = {".bit": "bitstream", ".vcd": "waveform"}
    files = dict.fromkeys(m.group(1) for l in lines for m in re.finditer(r"\b(build/[\w./-]+\.(?:bit|vcd))\b", l))
    chips = "".join(file_chip(f, kinds[f[f.rindex("."):]]) for f in files)
    out = f'<div class="out">{chips}</div>' if chips else ""
    return (f'<div class="demo gdemo" data-click="1" tabindex="0" data-cwd="{html.escape(cwd)}" data-cmd="{html.escape(cmd)}" '
            f'data-steps="{html.escape(json.dumps(steps))}" title="Click to run"><pre class="term g" style="min-height:{1.5 * len(lines) + 1.4:.1f}em">{first}</pre>{out}</div>')

# "on X only" wording in the guides -> a platform mark (site only; GitHub keeps the words)
def platform_text():
    return [
    ("<td>Windows</td>", f"<td>{platform('Windows')}</td>"),
    ("<td>Linux</td>", f"<td>{platform('Linux')}</td>"),
    ("On Windows, the first run asks", f"{platform('Windows')} The first run asks"),
    ("(on Windows, the shortshift app from Start)", f"({platform('Windows')} the shortshift app from Start)"),
    ("If Git is missing on Ubuntu/Debian, run", f"{platform('Ubuntu', 'Debian')} If Git is missing, run"),
    ("(Windows: inside", f"({platform('Windows')} inside"),
    ("On Ubuntu or Debian, if <code>curl</code> is missing, run:", f"{platform('Ubuntu', 'Debian')} If <code>curl</code> is missing, run:"),
    ("On Arch, setup installs", f"{platform('Arch Linux')} Setup installs"),
    (" (Ctrl+Alt+T on Ubuntu).", f". {platform('Ubuntu')} Ctrl+Alt+T."),
    ]

def prev_next(src, body):
    """Guides read in order (GUIDES[:3]): a Prev button above the title and a Next button at
    the end replace the Markdown's inline 'First, set up' and 'Next:' links on the site."""
    order = [g for g in GUIDES[:3]]
    i = next((k for k, g in enumerate(order) if g[0] == src), None)
    if i is None:
        return body
    body = re.sub(r"<p>Next: .*?</p>", "", body, flags=re.S)
    body = re.sub(r" First, <a [^>]*>set up shortshift</a>\.", "", body)
    body = body.replace("<p>Install shortshift, its toolchain, a code editor and the examples.</p>", "")
    if i > 0:
        p = order[i - 1]
        body = f'<a class="pn prev" href="{p[1]}">← {html.escape(p[2])}</a>' + body
    if i + 1 < len(order):
        n = order[i + 1]
        body += f'<p class="pnrow"><a class="pn next" href="{n[1]}">Next: {html.escape(n[2])} →</a></p>'
    return body

def render_guides():
    (OUT / "guides").mkdir(parents=True, exist_ok=True)
    for src, pg, title, _ in GUIDES:
        md = gfm_lists(fix_links((ROOT / src).read_text(), src))
        body = markdown.markdown(md, extensions=["tables", "fenced_code", "toc", "sane_lists"])
        body = re.sub(r'<pre><code class="language-console">(.*?)</code></pre>', console_block, body, flags=re.S)
        body = re.sub(r'<pre><code class="language-(systemverilog|verilog|tcl|toml)">(.*?)</code></pre>', highlight, body, flags=re.S)
        body = re.sub(r'<!-- file: (.*?) -->\s*(<pre.*?</pre>)', file_card, body, flags=re.S)
        # a Markdown section wrapped in <!-- site:install OS --> ... <!-- /site:install --> becomes the
        # landing page's install block for that OS (GitHub keeps the Markdown)
        body = re.sub(r"<!-- site:install (\w+) -->.*?<!-- /site:install -->",
                      lambda m: f'<div class="install-block">{install_html(m.group(1))}</div>', body, flags=re.S)
        if src == "guides/setup.md":
            for os_, slug in (("windows", "windows-1011"), ("linux", "linux-ubuntu-debian-or-arch"), ("macos", "macos")):
                extra = distros() if os_ == "linux" else ""
                body = re.sub(rf'<h2 id="{slug}">', f'<h2 id="{slug}" class="osh"><span class="osi">{OS_ICON[os_]}</span>', body)
                if extra:
                    body = body.replace(f'Linux: Ubuntu, Debian or Arch</h2>', 'Linux</h2>')
            body = re.sub(r"(</h1>)", r"\1" + agent_banner(f"{SITE}/guides/setup.html"), body, count=1)
            cut = lambda s: body.index(f'<h2 id="{s}"')
            w, l, m, rest = cut("windows-1011"), cut("linux-ubuntu-debian-or-arch"), cut("macos"), cut("change-or-update-your-setup")
            panel = lambda o, a, z: f'<div class="ospanel" data-os="{o}">{body[a:z]}</div>'
            body = (body[:w] + '<div class="guide-os">' + os_picker(marks=False) + '<div class="ospanels flow">'
                    + panel("windows", w, l) + panel("linux", l, m) + panel("macos", m, rest) + '</div></div>' + body[rest:])
        # a Markdown section wrapped in <!-- site:demo NAME --> ... <!-- /site:demo --> becomes the
        # landing page's demo for that command (GitHub keeps the Markdown)
        body = re.sub(r"<!-- site:demo (\w+) -->.*?<!-- /site:demo -->", lambda m: demo_card(m.group(1), guide=True), body, flags=re.S)
        # the adder diagram becomes the landing page's board, stepping through a few sums
        body = re.sub(r'<img alt="([^"]*)" src="\.\./img/rca-basys3\.svg" />',
                      lambda m: f'<div class="board-demo" role="img" aria-label="{m.group(1)}">{basys3_svg()}'
                                '</div>', body)
        body = prev_next(src, body)
        for a, b in platform_text():
            body = body.replace(a, b)
        (OUT / "guides" / pg).write_text(page(f"{title} · shortshift", body, depth=1))
    lic = html.escape((ROOT / "LICENSE").read_text())
    (OUT / "guides/license.html").write_text(page("License · shortshift", f"<h1>License</h1><pre>{lic}</pre>", depth=1))

def images():
    pins = tomllib.loads((ROOT / "modules/images.toml").read_text())
    rows = []
    for key, p in pins.items():
        for arch, t in (p.get("tarball") or {}).items():
            rows.append((key, p.get("ref", ""), t["file"], t.get("size", 0)))
    return rows

# the OS marks: landing tabs and Setup guide headings
OS_ICON = {}
win = '<svg viewBox="0 0 24 24"><path d="M2 4.5l8.5-1.2v8.2H2zm9.5-1.3L22 1.8v9.7H11.5zM2 12.5h8.5v8.2L2 19.5zm9.5 0H22v9.7l-10.5-1.4z"/></svg>'
tux = '<svg viewBox="0 0 24 24"><path d="M12.504 0c-.155 0-.315.008-.48.021-4.226.333-3.105 4.807-3.17 6.298-.076 1.092-.3 1.953-1.05 3.02-.885 1.051-2.127 2.75-2.716 4.521-.278.832-.41 1.684-.287 2.489a.424.424 0 00-.11.135c-.26.268-.45.6-.663.839-.199.199-.485.267-.797.4-.313.136-.658.269-.864.68-.09.189-.136.394-.132.602 0 .199.027.4.055.536.058.399.116.728.04.97-.249.68-.28 1.145-.106 1.484.174.334.535.47.94.601.81.2 1.91.135 2.774.6.926.466 1.866.67 2.616.47.526-.116.97-.464 1.208-.946.587-.003 1.23-.269 2.26-.334.699-.058 1.574.267 2.577.2.025.134.063.198.114.333l.003.003c.391.778 1.113 1.132 1.884 1.071.771-.06 1.592-.536 2.257-1.306.631-.765 1.683-1.084 2.378-1.503.348-.199.629-.469.649-.853.023-.4-.2-.811-.714-1.376v-.097l-.003-.003c-.17-.2-.25-.535-.338-.926-.085-.401-.182-.786-.492-1.046h-.003c-.059-.054-.123-.067-.188-.135a.357.357 0 00-.19-.064c.431-1.278.264-2.55-.173-3.694-.533-1.41-1.465-2.638-2.175-3.483-.796-1.005-1.576-1.957-1.56-3.368.026-2.152.236-6.133-3.544-6.139zm.529 3.405h.013c.213 0 .396.062.584.198.19.135.33.332.438.533.105.259.158.459.166.724 0-.02.006-.04.006-.06v.105a.086.086 0 01-.004-.021l-.004-.024a1.807 1.807 0 01-.15.706.953.953 0 01-.213.335.71.71 0 00-.088-.042c-.104-.045-.198-.064-.284-.133a1.312 1.312 0 00-.22-.066c.05-.06.146-.133.183-.198.053-.128.082-.264.088-.402v-.02a1.21 1.21 0 00-.061-.4c-.045-.134-.101-.2-.183-.333-.084-.066-.167-.132-.267-.132h-.016c-.093 0-.176.03-.262.132a.8.8 0 00-.205.334 1.18 1.18 0 00-.09.4v.019c.002.089.008.179.02.267-.193-.067-.438-.135-.607-.202a1.635 1.635 0 01-.018-.2v-.02a1.772 1.772 0 01.15-.768c.082-.22.232-.406.43-.533a.985.985 0 01.594-.2zm-2.962.059h.036c.142 0 .27.048.399.135.146.129.264.288.344.465.09.199.14.4.153.667v.004c.007.134.006.2-.002.266v.08c-.03.007-.056.018-.083.024-.152.055-.274.135-.393.2.012-.09.013-.18.003-.267v-.015c-.012-.133-.04-.2-.082-.333a.613.613 0 00-.166-.267.248.248 0 00-.183-.064h-.021c-.071.006-.13.04-.186.132a.552.552 0 00-.12.27.944.944 0 00-.023.33v.015c.012.135.037.2.08.334.046.134.098.2.166.268.01.009.02.018.034.024-.07.057-.117.07-.176.136a.304.304 0 01-.131.068 2.62 2.62 0 01-.275-.402 1.772 1.772 0 01-.155-.667 1.759 1.759 0 01.08-.668 1.43 1.43 0 01.283-.535c.128-.133.26-.2.418-.2zm1.37 1.706c.332 0 .733.065 1.216.399.293.2.523.269 1.052.468h.003c.255.136.405.266.478.399v-.131a.571.571 0 01.016.47c-.123.31-.516.643-1.063.842v.002c-.268.135-.501.333-.775.465-.276.135-.588.292-1.012.267a1.139 1.139 0 01-.448-.067 3.566 3.566 0 01-.322-.198c-.195-.135-.363-.332-.612-.465v-.005h-.005c-.4-.246-.616-.512-.686-.71-.07-.268-.005-.47.193-.6.224-.135.38-.271.483-.336.104-.074.143-.102.176-.131h.002v-.003c.169-.202.436-.47.839-.601.139-.036.294-.065.466-.065zm2.8 2.142c.358 1.417 1.196 3.475 1.735 4.473.286.534.855 1.659 1.102 3.024.156-.005.33.018.513.064.646-1.671-.546-3.467-1.089-3.966-.22-.2-.232-.335-.123-.335.59.534 1.365 1.572 1.646 2.757.13.535.16 1.104.021 1.67.067.028.135.06.205.067 1.032.534 1.413.938 1.23 1.537v-.043c-.06-.003-.12 0-.18 0h-.016c.151-.467-.182-.825-1.065-1.224-.915-.4-1.646-.336-1.77.465-.008.043-.013.066-.018.135-.068.023-.139.053-.209.064-.43.268-.662.669-.793 1.187-.13.533-.17 1.156-.205 1.869v.003c-.02.334-.17.838-.319 1.35-1.5 1.072-3.58 1.538-5.348.334a2.645 2.645 0 00-.402-.533 1.45 1.45 0 00-.275-.333c.182 0 .338-.03.465-.067a.615.615 0 00.314-.334c.108-.267 0-.697-.345-1.163-.345-.467-.931-.995-1.788-1.521-.63-.4-.986-.87-1.15-1.396-.165-.534-.143-1.085-.015-1.645.245-1.07.873-2.11 1.274-2.763.107-.065.037.135-.408.974-.396.751-1.14 2.497-.122 3.854a8.123 8.123 0 01.647-2.876c.564-1.278 1.743-3.504 1.836-5.268.048.036.217.135.289.202.218.133.38.333.59.465.21.201.477.335.876.335.039.003.075.006.11.006.412 0 .73-.134.997-.268.29-.134.52-.334.74-.4h.005c.467-.135.835-.402 1.044-.7zm2.185 8.958c.037.6.343 1.245.882 1.377.588.134 1.434-.333 1.791-.765l.211-.01c.315-.007.577.01.847.268l.003.003c.208.199.305.53.391.876.085.4.154.78.409 1.066.486.527.645.906.636 1.14l.003-.007v.018l-.003-.012c-.015.262-.185.396-.498.595-.63.401-1.746.712-2.457 1.57-.618.737-1.37 1.14-2.036 1.191-.664.053-1.237-.2-1.574-.898l-.005-.003c-.21-.4-.12-1.025.056-1.69.176-.668.428-1.344.463-1.897.037-.714.076-1.335.195-1.814.12-.465.308-.797.641-.984l.045-.022zm-10.814.049h.01c.053 0 .105.005.157.014.376.055.706.333 1.023.752l.91 1.664.003.003c.243.533.754 1.064 1.189 1.637.434.598.77 1.131.729 1.57v.006c-.057.744-.48 1.148-1.125 1.294-.645.135-1.52.002-2.395-.464-.968-.536-2.118-.469-2.857-.602-.369-.066-.61-.2-.723-.4-.11-.2-.113-.602.123-1.23v-.004l.002-.003c.117-.334.03-.752-.027-1.118-.055-.401-.083-.71.043-.94.16-.334.396-.4.69-.533.294-.135.64-.202.915-.47h.002v-.002c.256-.268.445-.601.668-.838.19-.201.38-.336.663-.336zm7.159-9.074c-.435.201-.945.535-1.488.535-.542 0-.97-.267-1.28-.466-.154-.134-.28-.268-.373-.335-.164-.134-.144-.333-.074-.333.109.016.129.134.199.2.096.066.215.2.36.333.292.2.68.467 1.167.467.485 0 1.053-.267 1.398-.466.195-.135.445-.334.648-.467.156-.136.149-.267.279-.267.128.016.034.134-.147.332a8.097 8.097 0 01-.69.468zm-1.082-1.583V5.64c-.006-.02.013-.042.029-.05.074-.043.18-.027.26.004.063 0 .16.067.15.135-.006.049-.085.066-.135.066-.055 0-.092-.043-.141-.068-.052-.018-.146-.008-.163-.065zm-.551 0c-.02.058-.113.049-.166.066-.047.025-.086.068-.14.068-.05 0-.13-.02-.136-.068-.01-.066.088-.133.15-.133.08-.031.184-.047.259-.005.019.009.036.03.03.05v.02h.003z"/></svg>'
mac = '<svg viewBox="0 0 24 24"><path d="M12.152 6.896c-.948 0-2.415-1.078-3.96-1.04-2.04.027-3.91 1.183-4.961 3.014-2.117 3.675-.546 9.103 1.519 12.09 1.013 1.454 2.208 3.09 3.792 3.039 1.52-.065 2.09-.987 3.935-.987 1.831 0 2.35.987 3.96.948 1.637-.026 2.676-1.48 3.676-2.948 1.156-1.688 1.636-3.325 1.662-3.415-.039-.013-3.182-1.221-3.22-4.857-.026-3.04 2.48-4.494 2.597-4.559-1.429-2.09-3.623-2.324-4.39-2.376-2-.156-3.675 1.09-4.61 1.09zM15.53 3.83c.843-1.012 1.4-2.427 1.245-3.83-1.207.052-2.662.805-3.532 1.818-.78.896-1.454 2.338-1.273 3.714 1.338.104 2.715-.688 3.559-1.701"/></svg>'
OS_ICON.update(windows=win, linux=tux, macos=mac)

def index():
    win, tux, mac = OS_ICON["windows"], OS_ICON["linux"], OS_ICON["macos"]
    guides = "".join(f'<a class="card" href="guides/{pg}"><h3>{t}</h3><p>{d}</p></a>' for _, pg, t, d in GUIDES[:3])
    imgs = "".join(f'<li><a href="{IMAGES}/{html.escape(f)}">{html.escape(f)}</a> ({s/1e6:.0f} MB): <code>{html.escape(r)}</code></li>' for k, r, f, s in images())
    ex = "".join(f'<li><a href="{GH}/tree/trunk/examples/{e.name}">examples/{e.name}</a></li>' for e in tracked_examples())
    vers = "".join(f'<li>v{v}: <a href="{RELEASES}/download/v{v}/shortshift.exe">shortshift.exe</a>, <a href="{RELEASES}/download/v{v}/shortshift-x86_64-unknown-linux-musl.tar.gz">Linux x86_64</a>, <a href="{RELEASES}/download/v{v}/images.toml">images.toml</a></li>' for v in reversed(versions()))
    body = f"""
<h2 class="tag">Build FPGA designs with one command</h2>
<ul class="facts">
<li>A project is its <code>shortshift.toml</code>, HDL and constraints file.</li>
<li>Editor tasks for every project: <kbd>Ctrl+Shift+B</kbd> builds, <em>shortshift: sim</em> simulates, <em>shortshift: flash</em> programs the board.</li>
<li>Every build is recorded in the project's build history.</li>
<li>Runs on Linux and Windows (through WSL2); macOS later.</li>
<li>Builds also run with Vivado or opensstore (split flow); simulations also with Verilator.</li>
</ul>
{demos()}
<h2>Guides</h2>
<div class="grid">{guides}</div>
<p class="small">Every command: <code>shortshift --help</code> · every option: <a href="{GH}/blob/trunk/guides/reference.md">reference on GitHub</a></p>
"""
    srcs = f"""<h1>All sources</h1>
<div class="appendix">
<h3>Code</h3><ul>
<li><a href="{GH}">dsandall/shortshift_launcher</a>: shortshift itself (MIT).</li>
<li><a href="https://github.com/dsandall/openxc7_install">dsandall/openxc7_install</a>: the default openXC7 toolchain recipe shortshift builds (BSD-3-Clause, from openXC7's installer).</li>
<li><a href="https://github.com/dsandall/opensstore">dsandall/opensstore</a>: the optional split-flow toolchain, which builds a design as cached partitions (MIT; nextpnr and Yosys patches ISC).</li>
</ul>
<h3>Guides and documents</h3><ul>
{"".join(f'<li><a href="guides/{pg}">{t}</a> (<a href="{GH}/blob/trunk/{src}">{src}</a>)</li>' for src, pg, t, _ in GUIDES)}
<li><a href="{GH}">README.md</a>: the repository's front page, on GitHub</li>
<li><a href="{GH}/blob/trunk/guides/reference.md">guides/reference.md</a>: every command, the shortshift.toml fields, add-ons and the repository layout</li>
<li><a href="guides/license.html">License</a> (<a href="{GH}/blob/trunk/LICENSE">LICENSE</a>)</li>
<li><a href="{GH}/blob/trunk/crates/launcher_cli/ARCHITECTURE.md">crates/launcher_cli/ARCHITECTURE.md</a>: how the launcher is put together</li>
</ul>
<h3>Example projects</h3><ul>{ex}</ul>
<h3>Downloads</h3><ul>
<li><a href="{SITE}/install.sh">install.sh</a>: the Linux installer; <a href="{SITE}/install.ps1">install.ps1</a>: the Windows one, which fetches shortshift.exe</li>
<li><a href="{DL}/shortshift.exe">shortshift.exe</a>: the Windows installer (also the <code>shortshift</code> command on Windows); <a href="{DL}/VERSION">VERSION</a></li>
<li><a href="{DL}/shortshift-x86_64-unknown-linux-musl.tar.gz">Linux x86_64</a> and <a href="{DL}/shortshift-aarch64-unknown-linux-musl.tar.gz">Linux arm64</a> launchers (each with a <code>.sha256</code>)</li>
<li><a href="{DL}/shortshift-wsl-x86_64.tar.gz">shortshift-wsl-x86_64.tar.gz</a>: the Windows installer's Linux system</li>
<li><a href="{SITE}/schema.json">schema.json</a>: the project file's schema, for editors (each release's own at <code>/schema/&lt;version&gt;.json</code>)</li>
<li>Every release (install an older one with <code>SHORTSHIFT_VERSION=vX.Y.Z</code>, or <code>shortshift update --version X.Y.Z</code>): <ul>{vers}</ul></li>
<li><details><summary>Toolchain images for this release (for maintainers; pinned by SHA-256)</summary><ul>{imgs}</ul></details></li>
</ul>
<h3>The tools shortshift installs</h3><p><a href="built-on.html">Built On</a>: every tool, by stage, with its license.</p>

</div>"""
    hero = f"""<section class="hero" id="install"><div class="in">
<h1>Free. Fast. FPGA. <span class="ver">v{VERSION}</span></h1>
<p class="lede">shortshift:</p><ul class="lede pts"><li>installs FPGA toolchains</li><li>versions your bitstreams</li><li>simulates or flashes your FPGA</li></ul><p class="lede">The shortshift installer gets you set up with shortshift in the terminal, a code editor, and a waveform viewer.</p>
{os_picker()}
<div class="ospanels">{"".join(f'<div class="ospanel" data-os="{o}">{install_html(o)}</div>' for o in ("linux", "windows", "macos"))}</div>
<noscript><p class="small">Linux: <code>curl -fsSL {SITE} | sh</code> · Windows (PowerShell): <code>irm {SITE} | iex</code> or <a href="{DL}/shortshift.exe">shortshift.exe</a> · macOS: not yet</p></noscript>
</div></section>"""
    (OUT / "sources.html").write_text(page("All sources · shortshift", srcs))
    (OUT / "index.html").write_text(page(f"shortshift: build FPGA designs with one command", body, hero=hero))

# the feature cards: each runs a short replay of the real command's output on hover/focus/tap.
# Line formats follow launcher_cli (tool_output::format_step, style::done_line, flash.rs) for the
# rca example on 0.1.4; timings are from a real build, shortened.
DEMOS = [
    ("Simulate", "testbench → waveform", "shortshift sim", [
        ["spin", "[sim] |compile       | iverilog  tb_rca            ", 600, " 0.3s"],
        ["line", "[sim] |run           | vvp       tb_rca", 150],
        ["line", "VCD info: dumpfile build/rca.vcd opened for output.", 250],
        ["line", "~PASS: all 256 sums correct~", 300],
        ["line", "tb_rca.v:23: $finish called at 2560000 (1ps)", 120],
        ["line", "[sim] ~done~ [(log: ^build/sim.log^, waveform: ^build/rca.vcd^)", 100],
        ["type", "surfer build/rca.vcd", 900]]),
    ("Build", "HDL → bitstream", "shortshift build", [
        ["spin", "[build] |synthesize    | yosys     rca_top           ", 900, " 1.2s"],
        ["spin", "[build] |place & route | nextpnr   rca_top           ", 1100, " 2.1s"],
        ["spin", "[build] |bitstream     | prjxray   rca_top           ", 500, " 0.6s"],
        ["line", "[build] ~done:~ ^build/openxc7/rca_top.bit^ [(log: build/openxc7/build.log)", 150],
        ["line", "[vault] ~ok~ run recorded: design 7683a899… build b83706d5… wall 4.2s", 100],
        # a second project with Vivado: ~61 s total for the otter core (measured build time,
        # cpe233-otter); the per-stage split is an estimate. Counters run fast (5th field = shown s).
        ["type", "shortshift build --project ../riscv-otter --toolchain vivado", 900],
        ["spin", "[build] |synthesize    | vivado    OTTER_Wrapper_Programmable ", 1300, "22.4s", 22.4],
        ["spin", "[build] |place & route | vivado    OTTER_Wrapper_Programmable ", 1500, "27.1s", 27.1],
        ["spin", "[build] |bitstream     | vivado    OTTER_Wrapper_Programmable ", 900, "11.6s", 11.6],
        ["line", "[build] ~done:~ ^build/vivado/OTTER_Wrapper_Programmable.bit^ [(log: build/vivado/build.log)", 150]]),
    ("Flash", "bitstream → board", "shortshift flash", [
        ["line", "[flash] ^build/openxc7/rca_top.bit^ -> basys3", 300],
        # openFPGALoader's own lines, as a real Basys3 flash printed them (Windows run, 2026-12-11)
        ["line", "Jtag frequency : requested 6.00MHz   -> real 6.00MHz", 200],
        ["line", "Open file ~DONE~", 120],
        ["line", "Parse file ~DONE~", 120],
        ["line", "load program", 120],
        ["bar", "Load SRAM: ", 1300],
        ["line", "~Done~", 200],
        ["line", "Shift IR 35", 100],
        ["line", "ir: 1 isc_done 1 isc_ena 0 init 1 done 1", 100],
        ["line", "[flash] ~done~", 100]]),
]

DISTRO = [("Ubuntu", "ubuntu", "#E95420"), ("Debian", "debian", "#D70A53"), ("Arch Linux", "archlinux", "#1793D1")]

def distro_svg(name):
    """One distro mark (Simple Icons, CC0; assets/distros/) in its own colour."""
    _, f, col = next(d for d in DISTRO if d[0] == name)
    svg = (ROOT / "assets/distros" / f"{f}.svg").read_text()
    svg = re.sub(r"<title>.*?</title>", f"<title>{name}</title>", svg)
    return svg.replace('<svg role="img"', f'<svg role="img" aria-label="{name}" style="fill:{col}"')

def platform(*names):
    """An inline platform mark for 'on X only' text in the guides: OS or distro logos."""
    os_ = {"Windows": "windows", "Linux": "linux", "macOS": "macos"}
    marks = "".join(OS_ICON[os_[n]] if n in os_ else distro_svg(n) for n in names)
    label = {("Ubuntu", "Debian"): "Ubuntu/Debian", ("Arch Linux",): "Arch"}.get(names, " / ".join(names))
    return f'<span class="pf">{marks}<span>{label}</span></span>'

def distros():
    """Ubuntu, Debian and Arch marks (Simple Icons, CC0; assets/distros/) shown under Linux's
    icon while Linux is picked: the distributions install.sh supports."""
    return '<span class="distros">' + "".join(distro_svg(n) for n, _, _ in DISTRO) + "</span>"

def os_picker(marks=True):
    """The Linux / Windows / macOS tab row (icons only). Panels are .ospanel[data-os]; the page
    script picks the visitor's OS. Landing hero and Setup guide."""
    # the distro marks sit beside the button, not in it: Firefox clips a button's overflow
    b = lambda o, name, extra="": f'<span class="osb"><button role="tab" data-os="{o}" aria-label="{name}" title="{name}">{OS_ICON[o]}</button>{extra}</span>'
    return '<div class="os" role="tablist">' + b("linux", "Linux", distros() if marks else "") + b("windows", "Windows") + b("macos", "macOS") + '</div>'

def agent_banner(url):
    """'Give this link to your AI agent': the page's URL in the same click-to-copy line."""
    return ('<div class="agent"><b>Using an AI coding agent?</b> Give it this page\'s link and ask it to '
            'install shortshift: it can run these steps for you.' + cmd(url, "") + '</div>')

def install_html(os_):
    """One OS's install block: the one-line command OR a download, and the next-steps card the
    download opens. The landing page's OS tabs and the Setup guide both use it."""
    if os_ == "macos":
        return mac_panel()
    if os_ == "windows":
        return f'''<div class="either">{cmd(f"irm {SITE} | iex", "PS>")}<span class="or">or</span><a class="btn2 dl" href="{DL}/shortshift.exe">Download shortshift.exe</a>
<div class="dlcard" role="status" hidden><button type="button" class="x" aria-label="Close">×</button><b>Next: open shortshift.exe</b><ol>
<li>If Windows says "Windows protected your PC", click <em>More info</em>, then <em>Run anyway</em>. The installer is not code-signed yet.</li>
<li>Click <em>Install</em> and approve the administrator prompt.</li>
<li>Restart once when asked; setup carries on after you sign in.</li></ol></div></div>'''
    return f'''<div class="either">{cmd(f"curl -fsSL {SITE} | sh")}<span class="or">or</span>{dropdown("Download shortshift", [("x86_64 (most PCs)", "x86_64-unknown-linux-musl"), ("arm64", "aarch64-unknown-linux-musl")])}
<div class="dlcard" role="status" hidden><button type="button" class="x" aria-label="Close">×</button><b>Next: unpack it and run setup</b><ol>
<li>In a terminal, in your downloads folder: <code>tar xzf shortshift-*.tar.gz</code></li>
<li><code>cd shortshift-*/ &amp;&amp; ./shortshift setup</code></li>
<li>shortshift needs Docker: <code>./shortshift doctor</code> says how to get it.</li></ol></div></div>'''

def dropdown(label, items):
    """A download button that opens a small menu, one entry per CPU; each entry is a .dl link
    (it shows the panel's next-steps card)."""
    links = "".join(f'<a class="dl" href="{DL}/shortshift-{target}.tar.gz">{html.escape(name)}</a>' for name, target in items)
    return f'<details class="dd"><summary class="btn2">{html.escape(label)} <span class="car">▾</span></summary><div class="menu">{links}</div></details>'

# macOS: shown as if released, so the page is ready for it. The live site
# builds with SS_SITE_MAC=0 until the macOS binaries are published.
MAC_READY = os.environ.get("SS_SITE_MAC", "1") == "1"

def mac_panel():
    if not MAC_READY:
        return "<p>Not available yet. Meanwhile, a Linux or Windows computer works.</p>"
    return f'''<div class="either">{cmd(f"curl -fsSL {SITE} | sh")}<span class="or">or</span>{dropdown("Download shortshift", [("Apple silicon (M1 and later)", "aarch64-apple-darwin"), ("Intel", "x86_64-apple-darwin")])}
<div class="dlcard" role="status" hidden><button type="button" class="x" aria-label="Close">×</button><b>Next: unpack it and run setup</b><ol>
<li>In Terminal, in your Downloads folder: <code>tar xzf shortshift-*.tar.gz</code></li>
<li><code>cd shortshift-*/ &amp;&amp; xattr -d com.apple.quarantine shortshift &amp;&amp; ./shortshift setup</code> (the first command lets macOS run a program that is not notarized yet)</li>
<li>shortshift needs Docker Desktop, OrbStack or Colima: <code>./shortshift doctor</code> says how to get one.</li></ol></div></div>'''

def basys3_svg():
    """An abstract Basys3 for the Flash demo: the FPGA, its DONE light, the 8 switches and 5 LEDs
    the adder uses. The demo script lights DONE, then steps SW7..SW0 and shows LD4..LD0 = sum."""
    x = lambda i: 306 - i * 26          # column of SW i / LD i (0 at the right)
    leds = "".join(f'<g transform="translate({x(i)} 77)"><rect class="silk" x="-7" y="-5" width="14" height="10" rx="1"/>'
                   f'<path class="pin" d="M-5 0h-2M5 0h2"/><rect class="led" data-i="{i}" x="-3" y="-3" width="6" height="6" rx="1"/>'
                   '</g>' for i in range(5))
    sws = "".join(f'<g class="sw" data-i="{i}" transform="translate({x(i)} 97)"><rect class="silk" x="-9" y="-4" width="18" height="28" rx="1"/>'
                  '<path class="pin" d="M-7 2h-2M-7 10h-2M-7 18h-2M7 2h2M7 10h2M7 18h2"/>'
                  '<rect class="swb" x="-6" y="0" width="12" height="20" rx="1"/><rect class="slot" x="-3" y="2" width="6" height="16" rx="1"/>'
                  f'<rect class="knob" x="-4" y="12" width="8" height="6" rx="1"/></g>' for i in range(8))
    digits = "".join(f'<g transform="translate({126+k*16} 41)"><path class="seg" d="M3 0h6M2 2v6M10 2v6M3 10h6M2 12v6M10 12v6M3 20h6"/><circle class="seg" cx="13" cy="20" r=".5"/></g>' for k in range(4))
    header = "".join(f'<rect class="pad" x="{282+k*6}" y="{hy}" width="2" height="2"/>' for k in range(6) for hy in (9, 15))
    holes = "".join(f'<circle class="hole" cx="{hx}" cy="{hy}" r="3.5"/>' for hx, hy in [(12, 12), (328, 12), (12, 124), (328, 124)])
    return f"""<svg class="board" viewBox="0 0 340 136" role="img" aria-label="A Basys3 board: after flashing, the DONE light comes on and the LEDs show the sum of the switches">
<rect class="pcb" x="1" y="1" width="338" height="134" rx="9"/>
<path class="trace" d="M26 30h7l5-5h65l9 9v41l10 10h46M26 34h4l6-5h64l8 8v42l10 10h55M99 49h14M99 53h14M196 45h10l6-6v-22h66M196 49h14l6-6v-22h62M177 95h139M177 91h139M25 92h71l8 8v18M25 96h67l8 8v14"/>
{holes}
<rect class="silk" x="27" y="6" width="49" height="21" rx="2"/><rect class="metal" x="31" y="1" width="23" height="20" rx="2"/>
<rect class="socket" x="35" y="3" width="15" height="7" rx="1"/><path class="pin" d="M37 16h11"/>
<circle class="done" cx="100" cy="16" r="3"/><text class="donet" x="107" y="18.5">DONE</text>
<rect class="socket" x="278" y="5" width="39" height="17" rx="1"/>{header}
<rect class="silk" x="34" y="31" width="66" height="58" rx="2"/>
<rect class="chip" x="42" y="39" width="50" height="42" rx="2"/><path class="lid" d="M44 41h46v16L44 72Z"/>
<circle class="dot" cx="47" cy="44" r="1.2"/><text class="chipt" x="67" y="59">ARTIX-7</text>
<rect class="silk" x="117" y="34" width="79" height="34" rx="2"/><rect class="dig" x="120" y="37" width="73" height="28" rx="2"/>{digits}
<text class="brand" x="25" y="111">Basys 3</text>
{leds}{sws}
</svg>"""

DEMO_FILES = {
    "Build": (None, [("build/openxc7/rca_top.bit", "bitstream: what shortshift flash loads"),
                     ("build/vivado/OTTER_Wrapper_Programmable.bit", "the Vivado build's bitstream")], None),
    "Simulate": (None, ("build/rca.vcd", "waveform: open it in Surfer (above) or in the editor with Vaporview"), ("img/rca-surfer.png", "build/rca.vcd open in Surfer: sw, a, b, sum and cout around the carry at 1280 ns")),
    "Flash": (("build/openxc7/rca_top.bit", "from shortshift build"), ("Basys3", "the board runs the design"), "board"),
}

def demo_card(name, guide=False):
    """One command's demo: its terminal replay and the files it produces. The landing page
    shows all three; a guide shows the one for its step (click to run, no side label, no
    second Vivado build, and no board: the guide's next step shows it)."""
    import json
    _, text, command, steps = next(d for d in DEMOS if d[0] == name)
    fin, fout, img = DEMO_FILES[name]
    outs = fout if isinstance(fout, list) else [fout]
    if guide:
        cut = next((i for i, s in enumerate(steps) if s[0] == "type" and "--toolchain" in s[1]), len(steps))
        steps, outs = steps[:cut], [o for o in outs if "vivado" not in o[0]]
        img = None if img == "board" else img
    # a chip appears when its path is printed (a file is written), an input when the run
    # starts, the rest (the board, the screenshot) when the run ends
    chip = lambda c, arrow, when: file_chip(c[0], c[1], arrow, when)
    extra = (chip(fin, "←", "@start") if fin else "") + "".join(chip(o, "→", o[0] if "/" in o[0] else "@end") for o in outs)
    pic = basys3_svg().replace('<svg class="board"', '<svg data-when="@end" class="board"', 1) if img == "board" else f'<img class="shot" data-when="@end" src="{"../" if guide else ""}{img[0]}" alt="{html.escape(img[1])}" loading="lazy">' if img else ""
    term = (f'<pre class="term" aria-label="{html.escape(command)} example output"><span class="cw">~/ss-examples/rca</span> <span class="pr">$</span> {html.escape(command)}</pre>'
            f'<div class="out">{extra}{pic}</div>')
    if guide:
        return (f'<div class="demo gdemo" data-click="1" tabindex="0" title="Click to run" data-cmd="{html.escape(command)}" '
                f'data-steps="{html.escape(json.dumps(steps))}">{term}</div>')
    return (f'<div class="demo" tabindex="0" data-cmd="{html.escape(command)}" data-steps="{html.escape(json.dumps(steps))}">'
            f'<div class="dl"><b>{name}</b><p>{html.escape(text)}</p></div><div>{term}</div></div>')

def demos():
    return "\n".join(demo_card(d[0]) for d in DEMOS)

# the Built On page: what shortshift installs, by stage. Licences: THIRD_PARTY.md where it
# names them, else each project's repository licence (GitHub/GitLab API, 2026-12-11).
# Years: first commit in the public repository (older projects predate it) to the last push;
# "now" = pushed in 2026. Checked 2026-12-11.
BUILT_ON = [
    ("Synthesis", [("Yosys", "github.com/YosysHQ/yosys", "ISC", "2013", "now")]),
    ("Place and route", [("nextpnr", "github.com/YosysHQ/nextpnr", "ISC", "2018", "now"),
                         ("openXC7 (nextpnr-xilinx)", "github.com/openXC7/nextpnr-xilinx", "ISC", "2018", "now"),
                         ("opensstore", "github.com/dsandall/opensstore", "MIT; patches ISC", "2026", "now")]),
    ("Bitstream", [("Project X-Ray", "github.com/f4pga/prjxray", "ISC", "2017", "2025"),
                   ("prjxray-db", "github.com/openXC7/prjxray-db", "CC0-1.0", "2017", "now"),
                   ("FASM", "github.com/chipsalliance/fasm", "Apache-2.0", "2018", "2022")]),
    ("Simulation", [("Icarus Verilog", "github.com/steveicarus/iverilog", "GPL-2.0", "1998", "now"),
                    ("Verilator", "github.com/verilator/verilator", "LGPL-3.0 or Artistic-2.0", "2006", "now")]),
    ("Programming the board", [("openFPGALoader", "github.com/trabucayre/openFPGALoader", "Apache-2.0", "2019", "now"),
                               ("usbipd-win (Windows)", "github.com/dorssel/usbipd-win", "GPL-3.0", "2020", "now")]),
    ("Editor", [("VSCodium", "github.com/VSCodium/vscodium", "MIT", "2018", "now"),
                ("slang-server", "github.com/hudson-trading/slang-server", "MIT", "2025", "now"),
                ("Vaporview", "github.com/Lramseyer/vaporview", "GPL-3.0", "2023", "now"),
                ("Even Better TOML (taplo)", "github.com/tamasfe/taplo", "MIT", "2020", "now"),
                ("Surfer (optional)", "gitlab.com/surfer-project/surfer", "EUPL-1.2", "2022", "now")]),
    ("Underneath", [("Docker Engine (moby)", "github.com/moby/moby", "Apache-2.0", "2013", "now"),
                    ("WSL2 (Windows)", "github.com/microsoft/WSL", "MIT", "2016", "now"),
                    ("Debian 13", "debian.org", "each package's own", "1993", "now")]),
]

# Related: not installed by shortshift. Same columns; "" = not applicable. Links with no
# scheme get https://; others are site-relative.
RELATED = [
    ("Open FPGA toolchains", [("F4PGA", "github.com/chipsalliance/f4pga", "Apache-2.0", "2019", "now"),
                              ("Project IceStorm", "github.com/YosysHQ/icestorm", "ISC", "2015", "now"),
                              ("Project Trellis", "github.com/YosysHQ/prjtrellis", "mixed (see repo)", "2018", "now"),
                              ("Apicula", "github.com/YosysHQ/apicula", "MIT", "2019", "now")]),
    ("Example designs", [("Hazard3 (riscv-hazard3)", "github.com/Wren6991/Hazard3", "Apache-2.0", "2021", "now"),
                         ("OTTER, Cal Poly (riscv-otter)", "", "used with permission", "", ""),
                         ("nandland UART", "nandland.com/uart-serial-port-module/", "free with credit", "", "")]),
    ("Hardware", [("Basys3 reference manual (Digilent)", "digilent.com/reference/programmable-logic/basys-3/reference-manual", "", "", ""),
                  ("7 Series configuration guide, UG470 (AMD)", "docs.amd.com/v/u/en-US/ug470_7Series_Config", "", "", "")]),
    ("Vendor toolchain", [("Vivado (AMD; your own install)", "www.amd.com/en/products/software/adaptive-socs-and-fpgas/vivado.html", "proprietary", "", "")]),
]

def project_table(groups):
    rows = ""
    for stage, tools in groups:
        rows += f'<tr class="stage"><th colspan="4">{stage}</th></tr>'
        for name, link, lic, y0, y1 in tools:
            yrs = f"{y0}–{y1}" if y0 else ""
            href = link[1:] if link.startswith("/") else f"https://{link}"
            shown = link[1:] if link.startswith("/") else link if len(link) < 48 else link.split("/")[0] + "/…"
            a = f'<a href="{href}">{html.escape(shown)}</a>' if link else ""
            rows += (f'<tr><td class="n">{html.escape(name)}</td><td class="y">{yrs}</td><td class="l">{html.escape(lic)}</td><td class="u">{a}</td></tr>')
    return f'<table class="bo"><thead><tr><th>Project</th><th>Years</th><th>License</th><th>Source</th></tr></thead><tbody>{rows}</tbody></table>'

def built_on():
    body = (f'<h1>Built On</h1><p class="lede">shortshift installs and runs these open-source projects.</p>' +
            project_table(BUILT_ON) +
            f'<h2>Related</h2><p>Not installed by shortshift: neighbouring projects, where the examples come from, and references.</p>' + project_table(RELATED) +
            f'<p class="small">Years: first public commit to latest push, checked December 2026. '
            f'Licenses and pinned versions: <a href="guides/third-party.html">Third-party code and tools</a>.</p>')
    (OUT / "built-on.html").write_text(page("Built On · shortshift", body))

def tracked_examples():
    """Example folders in git: local, untracked ones would link to pages that do not exist."""
    import subprocess
    names = subprocess.run(["git", "-C", str(ROOT), "ls-files", "examples"], capture_output=True, text=True).stdout.split()
    return [pathlib.Path(n.split("/")[1]) for n in sorted({"/".join(n.split("/")[:2]) for n in names if n.count("/") >= 2})]

def versions():
    """Released versions: the vX.Y.Z tags up to this one (the v0.2.x test tags are newer
    numbers that were never released, so they are left out)."""
    import subprocess
    cur = tuple(map(int, VERSION.split(".")))
    tags = subprocess.run(["git", "-C", str(ROOT), "tag", "-l", "v*"], capture_output=True, text=True).stdout.split()
    vs = sorted({tuple(map(int, t[1:].split("."))) for t in tags if re.fullmatch(r"v\d+\.\d+\.\d+", t)})
    return [".".join(map(str, v)) for v in vs if v <= cur] or [VERSION]

def main():
    OUT.mkdir(parents=True, exist_ok=True)
    (OUT / "img").mkdir(exist_ok=True)
    for f in ["rca-surfer.png"]:
        shutil.copy(ROOT / "assets" / f, OUT / "img" / f)
    (OUT / "img/guide").mkdir(exist_ok=True)
    for f in (ROOT / "assets/guide").glob("*"):
        if f.is_file():
            shutil.copy(f, OUT / "img/guide" / f.name)
    for f in ["shortshift-lockup.svg", "favicon.ico"]:
        shutil.copy(ROOT / "assets/logo" / f, OUT / "img" / f)
    # shortshift.toml's schema: latest at /schema.json, each release's own at /schema/<version>.json
    # (projects copied by `shortshift examples` point there; old versions stay on the server)
    (OUT / "schema").mkdir(exist_ok=True)
    shutil.copy(ROOT / "crates/launcher_cli/shortshift.schema.json", OUT / "schema.json")
    shutil.copy(ROOT / "crates/launcher_cli/shortshift.schema.json", OUT / "schema" / f"{VERSION}.json")
    render_guides()
    index()
    built_on()
    print(f"wrote {OUT} (shortshift {VERSION})")

if __name__ == "__main__":
    main()
