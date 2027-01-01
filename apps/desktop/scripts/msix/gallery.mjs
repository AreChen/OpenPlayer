import {readFileSync, writeFileSync} from 'node:fs'
import {join} from 'node:path'

export function writeGallery(root,data) {
const base=join(root,'Store')
const copy=Object.fromEntries(Object.keys(data.locales).map(l=>[l,JSON.parse(readFileSync(join(base,l,'listing.json'),'utf8'))]))
const locales={'zh-CN':'简体中文','en-US':'English','zh-Hant':'繁體中文','de-DE':'Deutsch','fr-FR':'Français','es-ES':'Español','pt-BR':'Português','ja-JP':'日本語','ko-KR':'한국어'}
const html=`<!doctype html>
<meta charset=utf-8>
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>OpenPlayer · Windows 4.4.0</title>
<style>
*{box-sizing:border-box}body{max-width:1340px;margin:auto;padding:0 4% 60px;background:#0d1017;color:#eee9e5;font-family:Inter,"Segoe UI","Microsoft Yahei UI",sans-serif}header,nav,.line,.split,.tools{display:flex;align-items:center;gap:15px;flex-wrap:wrap}
header,nav,.line{justify-content:space-between}header{padding:18px 0}header img{width:42px}header a{color:#efbb70}h1{font-size:clamp(22px,3vw,44px);letter-spacing:-.04em;line-height:1.14;margin:10px 0 22px}h2{margin:38px 0 18px;font-size:22px;letter-spacing:-.01em}h3{font-size:18px}.muted,small{color:#afaeb7}.hero{width:100%;border-radius:18px}nav{margin:8px 0 24px}nav button{font-weight:600;text-align:center;flex:1;border-radius:2px;padding:12px 0;background:none;color:#bdbcce;border:0;border-bottom:2px solid #393a44}button,select{background:#22252e;border:1px solid #393b44;color:inherit;border-radius:10px;padding:10px 14px;cursor:pointer;font:inherit}button:hover,select:hover,button:focus-visible,a{color:#fbd391}nav .active{border-bottom:2px solid #f4c47b;color:#f4c47b}a{text-decoration:none}a:hover{text-decoration:underline}article{margin:24px auto;display:grid;grid-template-columns:repeat(2,minmax(0,1fr));gap:18px 24px}figure{margin:0}figure img{width:100%;border-radius:12px}figcaption{color:#c2c2ce;font-size:15px;line-height:1.55;padding:12px 0}p,li{line-height:1.78}ul{padding-inline-start:21px}small{font-size:14px}#status{font-size:13px;border:1px solid #594c3e;color:#ecc68e;letter-spacing:.03em;border-radius:32px;padding:6px 12px}.split{align-items:flex-start;gap:42px}.split>div{min-width:0;flex:1.55}.split>aside{flex:1}hr{border:0;border-top:1px solid #30313b;margin:34px 0}#caption{max-width:800px;font-size:18px}#more{display:block;margin:58px 0}#more img{width:100%;border-radius:12px}#more .two{display:grid;grid-template-columns:1fr 1fr;gap:16px}footer{font-size:14px;color:#a8acb5;margin-top:46px}#status2{font-size:14px;color:#dfbd87}@media(max-width:820px){article,#more .two{grid-template-columns:1fr}.split{display:block}nav{gap:8px}nav button{flex:auto;font-size:14px}.tools{gap:8px}}
</style>
<header><div class=line><img src="Store/Shared/AppTile.png" alt=""><strong>OpenPlayer</strong> <small>4.4.0　/　Windows x64</small></div><span id=status>本地预览　·　未送审</span></header>
<nav>${Object.keys(copy).map(key=>'<button data-key="'+key+'">'+(locales[key] ?? key)+'</button>').join('')}</nav>
<div id=content></div>
<section id=more><hr><h2>宣传海报　<small>仅供站外宣传</small></h2>
<div class=two>${['zh-CN','en-US'].map(key=>'<a href="Campaign/'+key+'.png"><img alt="'+key+'" src="Campaign/'+key+'.png"></a>').join('')}</div>
</section>
<footer>图中影片为原创演示素材。截图来自 Windows 本地测试安装包。商店横幅不含宣传文字。<br>OpenPlayer　·　<a href="https://github.com/AreChen/OpenPlayer">源码</a>　/　<a href="https://github.com/AreChen/OpenPlayer/issues">支持</a>　/　<a href="capture-manifest.json">截图校验清单</a></footer>
<script>
const data=${JSON.stringify(copy).replaceAll('<','\\u003c')}
const escapeText=t=>t.replaceAll('&','&amp;').replaceAll('<','&lt;').replaceAll('>','&gt;')
const nav=document.querySelectorAll('nav button')
function go(lang){
 const info=data[lang],dir='Store/'+lang+'/'
 document.documentElement.lang=lang
 for(const b of nav){const active=b.dataset.key===lang;b.classList.toggle('active',active);b.setAttribute('aria-pressed',active)}
 document.querySelector('#content').innerHTML='<a href="Store/Shared/SuperHero.png"><img class=hero alt="City of Glass" src="Store/Shared/SuperHero.png"></a>'+
 '<div class=line style="margin-top:24px"><small>Microsoft Store　/　'+lang+'</small><div class=tools><a href="'+dir+'listing.txt">TXT</a>　<a href="'+dir+'listing.json">JSON</a></div></div>'+
 '<h1>'+escapeText(info.title)+'</h1><p id=caption>'+escapeText(info.shortDescription)+'</p>'+
 '<article>'+Object.entries(info.captions).map(([file,caption])=>'<figure><a href="'+dir+file+'"><img width="1600" height="900" style="height:auto" alt="'+escapeText(file)+'" src="'+dir+file+'"></a><figcaption>'+escapeText(caption)+'</figcaption></figure>').join('')+'</article>'+
 '<hr><div class=split><div><div class=line><h3>详细介绍</h3><button id=copy>复制</button></div>'+info.description.split('\\n\\n').map(t=>'<p>'+escapeText(t)+'</p>').join('')+'</div>'+
 '<aside><h3>特色功能</h3><ul>'+info.features.map(t=>'<li>'+escapeText(t)+'</li>').join('')+'</ul></aside></div>'
 document.querySelector('#copy').onclick=async event=>{const btn=event.currentTarget;try{await navigator.clipboard.writeText(info.description);btn.textContent='已复制'}catch{location.href=dir+'listing.txt'}}
}
for(const b of nav)b.onclick=()=>go(b.dataset.key);go('zh-CN')
</script>`
writeFileSync(join(root,'index.html'),html)
}
