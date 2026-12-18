import {valid,rate,book,decimal,preview,candles} from "./terminal-math.js";
import {plot} from "./terminal-plot.js";
import {en} from "./terminal-en.js";
import {translations} from "./terminal-locale.js";
import {qrImg} from "./gk-order-qr.js";

const $=id=>document.getElementById("dx"+id), desk=document.getElementById("desk");
const locale=document.documentElement.lang.toLowerCase(), words=translations[locale]||translations[locale.split("-")[0]]||{};
const t=k=>words[k]||en[k]||k, dash="—";
for(const n of desk.querySelectorAll("[data-t]")) n.textContent=t(n.dataset.t);
$("Search").placeholder=t("search");
$("Search").setAttribute("aria-label",t("search"));
$("Close").setAttribute("aria-label",t("close"));
const text=(id,value)=>{$(id).textContent=value};
const node=(tag,value,cls="")=>{
  const n=document.createElement(tag);
  if(value!=null)n.textContent=value;
  if(cls)n.className=cls;
  return n;
};
function pushLine(parent,k,v) {
  const line=node("div",null,"tx-line");
  line.append(node("span",k),node("b",v));parent.append(line);
}
let studyWindow=null,refreshStudies=null;
const instant=document.body.classList.contains("tx-instant");
const help=$("Help"), panelGroup=$("Panels");
function choosePanel(id){
  if(!["graph","book","order","list","info"].includes(id))return;
  desk.dataset.panel=id;
  setGroup("Panels","panel",id);
  if(id==="graph")requestAnimationFrame(draw);
}
function explain(id="how"){
  if(!["how","rules","price"].includes(id))return;
  if(!help.open)help.showModal();
  const section=document.getElementById(id);
  help.scrollTop=0;
  if(id!=="how"&&section)help.scrollTop=Math.max(0,section.getBoundingClientRect().top-help.getBoundingClientRect().top-68);
}
function initWorkspace(){
  const prefix=locale==="en"?"":"/"+locale;
  $("Exchange").href="https://genoryn.exchange"+(prefix?prefix+"/exchange":"/");
  $("Swap").href="https://genoryn.trade"+(prefix?prefix+"/swap":"/");
  $("Home").href="https://genoryn.io"+prefix+"/";
  const homeTitle=({de:"Zurück zu",fr:"Retour à",es:"Volver a",pt:"Voltar para",ru:"Вернуться на",tr:"Geri dön",ja:"戻る",ko:"돌아가기","zh-cn":"返回"})[locale]||"Back to";
  $("Home").title=homeTitle+" Genoryn.io";
  $("Home").setAttribute("aria-label",$("Home").title);
  $("History").href="https://genoryn.io"+prefix+"/trades";
  $(instant?"Swap":"Exchange").setAttribute("aria-current","page");
  if(instant){
    mode="quick";
    document.querySelector("#ticket h2").textContent="Quick Swap";
  }
  const themeButton=document.querySelector(".nav-theme");
  const themeName=themeButton?.getAttribute("aria-label")||"◐";
  $("Theme").setAttribute("aria-label",themeName);
  function theme(){
    const root=document.documentElement;
    const next=root.dataset.theme==="light"?"dark":"light";
    root.dataset.theme=next;
    try{localStorage.setItem("gk-theme",next)}catch{}
  }
  $("Theme").onclick=theme;
  const menu=document.querySelector(".nav-lang-menu"),langName=menu?.previousElementSibling?.getAttribute("aria-label")||"Language";
  $("Lang").setAttribute("aria-label",langName);
  const flag=menu?.querySelector('a[aria-current] img');
  if(flag)$("Lang").append(flag.cloneNode());
  $("Lang").append(node("span",locale.toUpperCase()));
  $("Lang").onclick=()=>{
    const grid=node("div",null,"tx-lang-grid");
    for(const option of menu?.querySelectorAll("a[data-lang]")||[]){
      const a=option.cloneNode(true);
      const lang=option.dataset.lang;
      a.href=(lang==="en"?"/":"/"+lang+(instant?"/swap":"/exchange"))+location.hash;
      a.onclick=()=>{try{localStorage.setItem("gk-lang",lang)}catch{}};
      grid.append(a);
    }
    const b=node("button",themeName);b.onclick=theme;
    dialog(langName,grid,b,href($("Home").title+" ↗",$("Home").href,"tx-cta"));
  };
  $("Guide").onclick=$("Learn").onclick=()=>explain();
  $("Exit").setAttribute("aria-label",t("close"));
  $("Exit").onclick=()=>help.close();
  help.onclose=()=>{if(/^#(how|rules|price)$/.test(location.hash))history.replaceState(null,"",location.pathname+location.search)};
  help.addEventListener("click",e=>{if(e.target===help)help.close()});
  for(const a of desk.querySelectorAll("a[href^='#']")){
    const id=a.getAttribute("href").slice(1);
    if(["price","rules","how"].includes(id))a.onclick=e=>{e.preventDefault();explain(id)};
  }
  group("Panels","panel",choosePanel);
  choosePanel("graph");
  if(/^#(how|rules|price)$/.test(location.hash))explain(location.hash.slice(1));
  if(instant&&/^#offer=[0-9a-f-]{12,32}$/i.test(location.hash))location.replace($("Exchange").href+location.hash);
  const postTitle=({de:"Angebot erstellen",fr:"Créer une offre",es:"Crear oferta",pt:"Criar oferta",ru:"Создать заявку",tr:"Teklif oluştur",ko:"주문 만들기",ja:"注文を作成","zh-cn":"创建挂单"})[locale]||"Create offer";
  const post=node("button");post.id="dxPost";post.append(node("span","+"),node("span",postTitle));post.title=postTitle;post.setAttribute("aria-label",postTitle);
  $("History").after(post);
  text("Newest",({de:"Neue Orders",fr:"Ordres récents",es:"Órdenes recientes",pt:"Ordens recentes",ru:"Новые заявки",tr:"Son emirler",ja:"新着注文",ko:"최근 주문","zh-cn":"最新挂单"})[locale]||"Recent orders");
  const studies=({de:"Indikatoren",fr:"Indicateurs",es:"Indicadores",pt:"Indicadores",ru:"Индикаторы",tr:"Göstergeler",ja:"指標",ko:"지표","zh-cn":"指标"})[locale]||"Indicators";
  $("Studies").title=studies;$("Studies").setAttribute("aria-label",studies);
  $("Studies").append(node("span",studies));
  $("Studies").onclick=()=>{if(window.GKStudies){
    const factor=fiat()?fx/1e8:1,unit=fiat()?"USD":"sat",period=interval;
    function bars(){
      return candles(orders?.trades||[],period).map(r=>({time:r.at,open:r.o*factor,high:r.h*factor,
        low:r.l*factor,close:r.c*factor,volume:r.v/1e8}));
    }
    studyWindow?.close();
    studyWindow=window.GKStudies.open({rows:bars(),interval:period,unit,lang:locale,volumeUnit:"GNR"});
    refreshStudies=()=>studyWindow?.update?.(bars());
  }};
  post.onclick=()=>composeOffer(postTitle);
  const inline=node("button","+ "+postTitle,"tx-publish");
  inline.onclick=post.onclick;
  document.querySelector(".tx-book .tx-filter").after(inline);
}
function composeOffer(title){
  opened="";
  let direction=side;
  const choose=node("div",null,"tx-pick"),options=["buy","sell"];
  const makeField=(name,label)=>{
    const box=node("label",label),field=node("input");
    field.id="dx"+name;field.inputMode="decimal";field.autocomplete="off";field.maxLength=19;field.placeholder="0.00";
    box.append(field);return [box,field];
  };
  const [amountBox,amount]=makeField("MakerAmount",t("amount")+" · GNR");
  const [paymentBox,payment]=makeField("MakerBTC",t("total")+" · BTC");
  const details=node("div"),next=action("review",confirmDraft);
  next.classList.add("tx-cta");
  const limits=node("small","0.00005121 – 21,000,000 GNR  ·  0.0001 – 1,000 BTC");
  function values(){
    const gnr=decimal(amount.value.trim(),8),sats=decimal(payment.value.trim(),8);
    return gnr>=5121&&gnr<=2100000000000000&&sats>=10000&&sats<=100000000000?{gnr,sats}:null;
  }
  function summarize(target,q){
    pushLine(target,t(direction),qty(q.gnr)+" GNR");
    pushLine(target,t("total"),qty(q.sats)+" BTC");
    pushLine(target,t("price"),number(rate(q),8)+" sat/GNR");
    if(active()&&fx)pushLine(target,"USD",dollars(q.sats*fx/1e8));
    if(active()&&ref){
      const d=(delta(q)-1)*100;
      pushLine(target,"GNR / BTC",(d>0?"+":"")+number(d,2)+"%");
      if(Math.abs(d)>25)target.append(node("b",t(d>=100?"higher":"away"),"loss"));
    }
  }
  function update(){
    const q=values();
    for(const b of choose.children)b.setAttribute("aria-pressed",String(b.dataset.side===direction));
    details.replaceChildren();
    next.disabled=!q;
    if(q)summarize(details,q);
    else if(amount.value&&payment.value)details.append(node("p",t("invalid"),"loss"));
  }
  function confirmDraft(){
    const q=values();if(!q)return;
    const until=now()+105;
    const preview=node("div");
    summarize(preview,q);
    const launch=href(title+" · "+t("desktop")+" (β)","genoryn-market:publish/"+[direction,q.gnr,q.sats,until].join("/"),"tx-cta");
    launch.rel="noreferrer";
    launch.onclick=e=>{
      if(!e.isTrusted||now()>=until){e.preventDefault();launch.replaceWith(node("p",t("lost")));return}
      launch.replaceWith(node("p",t("fees")));
    };
    const edit=action("close",form);
    edit.textContent="← "+title;
    const guide=action("rules",()=>{$("Dialog").close();explain("rules")});
    const manual=node("div");
    manual.append(node("small","v1.0.83 · Exchange → Publish an offer"),
      node("code",t(direction)+" · "+(q.gnr/1e8).toFixed(8)+" GNR · "+(q.sats/1e8).toFixed(8)+" BTC"));
    dialog(title,preview,node("p",t("reviewOnly")),manual,launch,guide,edit);
  }
  for(const k of options){
    const b=action(k,()=>{direction=k;update()});b.dataset.side=k;choose.append(b);
  }
  function form(){
    dialog(title,choose,amountBox,paymentBox,limits,details,node("p",t("reviewOnly")),next);
    amount.focus();update();
  }
  amount.oninput=payment.oninput=update;
  form();
}

const now=()=>Math.floor(Date.now()/1000);
const number=(n,d=2,min=0)=>n.toLocaleString("en-US",{maximumFractionDigits:d,minimumFractionDigits:min});
const qty=n=>number(n/1e8,8), short=n=>number(n/1e8,3);
const code=id=>"GNR-"+id.slice(0,12).toUpperCase().match(/.{4}/g).join("-");
const sum=(list,k)=>list.reduce((x,o)=>x+o[k],0);
const timestamp=at=>new Date(at*1000).toISOString().slice(5,16).replace("T"," ");
const timeLeft=n=>n<60?"<1m":n<3600?Math.floor(n/60)+"m":n<86400?Math.floor(n/3600)+"h "+Math.floor(n%3600/60)+"m":Math.floor(n/86400)+"d";
const dollars=n=>n<.005&&n>0?"<$0.01":"$"+number(n,2,2);
const link=id=>"https://genoryn.io/exchange#offer="+id;
let data=null, orders=null, ref=null, fx=0, usd=true, side="buy", mode="offer", chosen="", maxRows=30;
let offline=false, quickOnly=false, listView="trades", chart="candles", interval=86400, cursor=0, hover=null;
let quote=null, opened="",refreshing=false;
const active=()=>!!data&&data.now>=now()-45&&data.now<=now()+15;
const fiat=()=>usd&&!!fx;
const unit=p=>fiat()?"$"+number(p*fx/1e8,6,2):number(p,4)+" sat";
const total=s=>fiat()?dollars(s*fx/1e8):number(s)+" sat";
const eligible=o=>o.online&&o.expires>now();
const best=key=>orders?.[key].find(eligible);
const delta=o=>ref?rate(o)/ref.price:1;
const compact=(n,d=2)=>n>=1e6?number(n/1e6,d)+"M":n>=1e4?number(n/1e3,d)+"K":number(n,d);
function price(p) {
  if (!p) return dash;
  return fiat()?unit(p):number(p,5)+" sat";
}
function setGroup(key,type,value){
  for(const b of $(key).querySelectorAll("button"))b.setAttribute("aria-pressed",String(b.dataset[type]===String(value)));
}
function renderHeader(){
  const m=data?.market||{},day=orders?.trades.filter(r=>r.at>now()-86400)||[],last=orders?.trades.at(-1);
  const a=active(),change=m.change_24h;
  $("Dot").classList.toggle("ok",a);
  text("Status",a?t("live")+" · "+new Date(data.now*1000).toISOString().slice(11,19):t("stale"));
  text("Price",ref?price(ref.price):dash);
  text("Ref",t("reference")+(ref&&fiat()?" · "+number(ref.price,6)+" sat":""));
  text("Last",last?price(rate(last)):dash);
  $("Last").title=last?timestamp(last.at)+" UTC · "+number(rate(last),8)+" sat/GNR":"";
  text("Move",ref&&Number.isFinite(change)?(change>0?"+":"")+number(change,2)+"%":dash);
  $("Move").className=ref&&change?(change>0?"gain":"loss"):"";
  text("Vol",a?short(sum(day,"gnr"))+" GNR":dash);
  $("Vol").title=day.length+" · "+qty(sum(day,"sats"))+" BTC";
  text("Cap",ref&&valid(data.issued)&&fx?dollars(data.issued/1e8*ref.price*fx/1e8):dash);
  text("Unit",fiat()?"USD ⇄":"SAT ⇄");
  $("Unit").disabled=!fx;
  text("Quality",ref?(m.market_status?.startsWith("low")?t("low"):m.depth==="thin"?t("thin"):t("verified")):dash);
  $("Quality").classList.toggle("warn",m.market_status?.startsWith("low")||m.depth==="thin");
  text("Algo",m.algorithm==="gnr-price-3.1"?m.algorithm+" ↘":t("rules"));
  const pool=$("Pool");pool.replaceChildren();
  $("Totals").replaceChildren();
  if(a){
    const bids=orders.sell.filter(eligible),asks=orders.buy.filter(eligible);
    const bitcoin=sum(bids,"sats"), gnrs=sum(asks,"gnr");
    pushLine(pool,t("bid"),best("sell")?price(rate(best("sell"))):dash);
    pushLine(pool,t("ask"),best("buy")?price(rate(best("buy"))):dash);
    pushLine(pool,t("bids")+" · "+bids.length,qty(bitcoin)+" BTC");
    pushLine(pool,t("asks")+" · "+asks.length,short(gnrs)+" GNR");
    for(const [k,rows] of [["buy",asks],["sell",bids]]){
      const group=rows.filter(o=>o.expires>now()+900&&o.sats>=10000);
      const value=key=>{
        const n=group.reduce((acc,o)=>acc+BigInt(o[key]),0n);
        const f=String(n%100000000n).padStart(8,"0").replace(/0+$/,"");
        return String(n/100000000n)+(f?"."+f:"");
      };
      const box=$("Totals");
      box.append(node("b",t(k)+" · "+group.length,"tx-small"));
      pushLine(box,"GNR",value("gnr"));
      pushLine(box,"BTC",value("sats"));
      if(fx)pushLine(box,"USD",dollars(Number(value("sats"))*fx));
    }
    $("Totals").append(node("small",t("before")+" · "+t("expiry")+" > 15m"));
    const askValue=sum(asks,"sats");
    $("Mix").hidden=!(bitcoin+askValue);
    $("Mix").firstElementChild.style.width=(bitcoin/(bitcoin+askValue||1)*100)+"%";
    text("FX",fx?"BTC / USD "+dollars(fx)+" · "+timestamp(data.fx.time)+" UTC":t("unit")+" · BTC");
  }else{$("Mix").hidden=true;text("FX",t("stale"))}
}
function filtered(key) {
  const raw=$("Search").value.trim().toLowerCase();
  const query=raw.includes("#offer=")?raw.split("#offer=").at(-1):raw.replace(/^gnr-?/,"").replaceAll("-","");
  let rows=(orders?.[key]||[]).filter(o=>o.expires>now()&&(offline||o.online)&&(!quickOnly||o.min)&&(!query||o.id.startsWith(query)));
  if(maxRows&&!query&&rows.length>maxRows){
    const latest=rows.slice().sort((a,b)=>Number(b.online)-Number(a.online)||b.listed-a.listed);
    const ids=new Set(latest.slice(0,maxRows).map(o=>o.id));rows=rows.filter(o=>ids.has(o.id));
  }
  return rows;
}
function renderBook(){
  text("Scope",maxRows?"30":t("allRows"));
  $("Offline").setAttribute("aria-pressed",String(offline));
  $("QuickFilter").setAttribute("aria-pressed",String(quickOnly));
  for(const [k,id] of [["buy","Ask"],["sell","Bid"]]){
    const target=$(id+"Rows"), rows=filtered(k);
    const online=(orders?.[k]||[]).filter(eligible);
    text(id+"s",t(k==="buy"?"asks":"bids")+" ("+online.length+")");
    text(id+"Sum",online.length?total(sum(online,"sats")):dash);
    const max=rows.reduce((m,o)=>Math.max(m,o.gnr),1);
    const fragment=document.createDocumentFragment();
    if(!rows.length)fragment.append(node("p",active()?t("empty"):t("stale"),"tx-empty"));
    for(const o of rows){
      const x=delta(o), p=price(rate(o)),row=node("button");
      row.className="tx-level"+(Math.abs(x-1)>.25?" far":"")+(x>=2?" outlier":"")+(!o.online?" off":"");
      row.dataset.id=o.id;
      row.style.setProperty("--depth",Math.max(1,o.gnr/max*100)+"%");
      row.setAttribute("aria-pressed",String(mode==="offer"&&quote?.id===o.id));
      row.title=[code(o.id),p,qty(o.gnr)+" GNR",qty(o.sats)+" BTC",o.online?t("online"):t("offline"),o.min?"Quick Swap":""].join(" · ");
      const b=node("b",p);
      if(!o.online)b.prepend(node("i","○"));
      else if(o.min&&x<2)b.append(node("i","ϟ"));
      row.append(b,node("span",compact(o.gnr/1e8,4)),node("span",total(o.sats)));
      row.addEventListener("click",()=>select(o,true));
      fragment.append(row);
    }
    const top=target.scrollTop, focused=target.contains(document.activeElement)?document.activeElement.dataset.id:null;
    target.replaceChildren(fragment);target.scrollTop=top;
    if (focused) [...target.children].find(n=>n.dataset.id===focused)?.focus({preventScroll:true});
  }
  const a=best("buy"),b=best("sell");
  text("Mark",ref?price(ref.price):dash);
  text("Spread",t("spread")+" "+(a&&b?number((rate(a)/rate(b)-1)*100,2)+"%":dash));
}
function select(o,scroll){
  chosen=o.id;side=o.side==="sell_gnr"?"buy":"sell";mode="offer";
  history.replaceState(null,"","#offer="+chosen);
  renderTicket();renderBook();
  if(scroll)choosePanel("order");
}
function renderTicket(){
  setGroup("Side","side",side);setGroup("Mode","mode",mode);
  const single=mode==="offer", buying=side==="buy";
  $("Quick").hidden=single;$("Single").hidden=!single;
  $("Copy").hidden=!single;$("QR").hidden=!single;
  text("BoundText",t(buying?"ceiling":"floor")+" · "+t("limitOnly"));
  const o=chosen?orders?.[side].find(x=>x.id===chosen&&x.expires>now()):best(side);
  quote=null;
  let warn=t("fees"), warning=false;
  if(single){
    text("Name",o?code(o.id):dash);
    text("UnitPrice",o?price(rate(o)):dash);
    $("UnitPrice").title=o?number(rate(o),8)+" sat/GNR":"";
    text("Size",o?qty(o.gnr)+" GNR":dash);
    text("Expiry",o?timeLeft(o.expires-now()):dash);
    if(o&&active()&&eligible(o)){
      quote=o;
      if(delta(o)>=2){warn=t("higher");warning=true}
      else if(Math.abs(delta(o)-1)>.25){warn=t("away");warning=true}
    }else warn=chosen?t("unavailable"):t("empty");
  }else{
    const want=decimal($("Amount").value.trim(),8), limit=$("Limit").value.trim();
    const max=limit?decimal(limit,6):null;
    const band=data?.market?.depth==="thin"?10:20;
    if(!want||(limit&&!max))warn=$("Amount").value?t("invalid"):t("quickNote");
    else if(!ref)warn=t("stale");
    else{
      quote=preview(orders[side].filter(eligible),buying,want,ref.scaled,band,max);
      warn=quote?t("quickNote"):t("noMatch");
    }
    text("Parts",quote?t("parts")+" · "+quote.parts.length+"   /   "+price(rate(quote))+" / GNR":t("parts")+" · —");
  }
  text("Total",quote&&fx?dollars(quote.sats*fx/1e8):dash);
  text("BTC",quote?qty(quote.sats)+" BTC":dash);
  text("Warn",active()?warn:t("stale"));
  $("Warn").className="tx-note"+(warning?" loss":"");
  text("Open",t(side)+" · "+t("review"));
  for(const k of ["Open","Copy","QR"])$(k).disabled=!quote;
  if($("Dialog").open&&opened&&opened!==fingerprint())changed();
}
let watched="";
function watch(){
  const panel=$("Watch");
  if(!watched||!active()){panel.hidden=true;return}
  const pending=data.pending.some(row=>row.id===watched);
  const stillListed=orders.buy.concat(orders.sell).some(o=>o.id===watched);
  const clear=action("close",()=>{watched="";watch()});
  const status=pending?t("pending"):stillListed?t("online"):t("unavailable");
  panel.replaceChildren(node("b",code(watched)),node("span",status),href(t("all"),"https://genoryn.io/trades"),clear);
  panel.hidden=false;
}
function fillTape(box,content){
  const top=box.scrollTop, activeId=box.contains(document.activeElement)?document.activeElement.dataset.id:null;
  box.replaceChildren(content);box.scrollTop=top;
  if(activeId)[...box.children].find(r=>r.dataset.id===activeId)?.focus({preventScroll:true});
}
function tape(){
  setGroup("TradeTabs","list",listView);
  const box=$("Trades"), fragment=document.createDocumentFragment();
  if(listView==="orders"){
    const latest=[...(orders?.buy||[]),...(orders?.sell||[])].filter(eligible)
      .sort((a,b)=>b.listed-a.listed||a.id.localeCompare(b.id)).slice(0,30);
    if(!latest.length)fragment.append(node("p",active()?t("empty"):t("stale"),"tx-empty"));
    for(const o of latest){
      const bid=o.side==="buy_gnr", row=node("button",null,"tx-tape tx-recent-order");
      row.dataset.id=o.id;
      row.title=[bid?t("bids"):t("asks"),code(o.id),qty(o.gnr)+" GNR",qty(o.sats)+" BTC"].join(" · ");
      row.setAttribute("aria-label",row.title);
      row.append(node("span",timestamp(o.listed)),node("b",(bid?"↑ ":"↓ ")+price(rate(o)),bid?"gain":"loss"),
        node("span",short(o.gnr)),node("span",qty(o.sats)),node("span",total(o.sats)),node("span","↗"));
      row.onclick=()=>{if(eligible(o)&&active())select(o,true)};
      fragment.append(row);
    }
    fillTape(box,fragment);
    return;
  }
  const done=listView==="trades", rows=done?(orders?.trades||[]).slice(-80).reverse():(data?.pending||[]).filter(r=>valid(r.gnr)&&valid(r.sats)&&valid(r.since));
  if(!rows.length) fragment.append(node("p",active()?t("noData"):t("stale"),"tx-empty"));
  for(const [i,r] of rows.entries()){
    const row=node("div",null,"tx-tape"),p=rate(r),other=rows[i+1];
    const color=!done||!other||p===rate(other)?"":p>rate(other)?"gain":"loss";
    const tx=node("span",done?"↗":"…");
    if(done){
      const a=node("a","↗");
      a.href="https://genoryn.io/explorer#/tx/"+r.tx;a.target="_blank";a.rel="noopener noreferrer";a.title="GNR · "+r.tx;
      tx.replaceChildren(a);
    }
    row.title=qty(r.gnr)+" GNR · "+qty(r.sats)+" BTC";
    row.append(node("span",timestamp(done?r.at:r.since)),node("b",price(p),color),node("span",short(r.gnr)),node("span",qty(r.sats)),node("span",total(r.sats)),tx);
    fragment.append(row);
  }
  fillTape(box,fragment);
}
function draw(){
  const depth=chart==="depth";
  setGroup("Charts","chart",chart); setGroup("Intervals","i",interval);
  $("Range").hidden=depth;
  const bars=candles(orders?.trades||[],interval);
  const end=cursor||Math.floor(now()/interval)*interval;
  const available=$("Canvas").clientWidth-(fiat()?84:69);
  const count=Math.max(12,Math.floor(available/Math.max(7,interval===86400?available/31:8)));
  $("Back").disabled=!bars.length||end-(count-1)*interval<=bars[0].at;
  $("Next").disabled=$("Now").disabled=!cursor;
  text("ChartInfo",(depth?t("depthInfo"):fiat()?t("converted"):t("verified"))+" · UTC");
  plot({canvas:$("Canvas"),bars,depth,prices:[orders?.sell||[],orders?.buy||[]],end,interval,
    scale:fiat(),hover,t,qty:short,timestamp,label:p=>fiat()?unit(p):number(p,3),
    setReadout:(title,value)=>{
      text("OHLC",title);const tip=$("Tip");tip.hidden=!value;
      if(value&&hover){
        tip.textContent=value;
        tip.style.left=Math.max(0,Math.min($("Plot").clientWidth-tip.offsetWidth,hover.x+12))+"px";
        tip.style.top=Math.max(0,hover.y-tip.offsetHeight-12)+"px";
      }
    }});
}
function fingerprint(){
  return quote&&active()&&(!quote.parts||quote.parts.every(p=>orders[side].some(o=>o.id===p.id&&eligible(o)))) ? JSON.stringify([side,mode,quote.id,quote.gnr,quote.sats,quote.parts]) : "";
}
function changed(){
  opened="";$("Body").replaceChildren(node("p",t("lost")));text("Title",t("refresh"));
}
function dialog(title,...children){
  text("Title",title);$("Body").replaceChildren(...children);
  if(!$("Dialog").open)$("Dialog").showModal();
}
function action(key,fn){
  const b=node("button",t(key));b.onclick=fn;return b;
}
function href(value,url,cls){
  const a=node("a",value,cls);a.href=url;return a;
}
function dialogReady(){
  if(!opened||opened!==fingerprint()||quote?.expires<=now()){changed();return false}
  return true;
}
function copy(){
  if(!quote?.id||!active())return;
  const url=link(quote.id);
  navigator.clipboard.writeText(url).then(()=>{
    text("Copy",t("copied"));
    setTimeout(()=>text("Copy",t("copy")),1800);
  }).catch(()=>dialog(t("copy"),node("code",url)));
}
function review(kind){
  if(!quote||!active()||quote.expires<=now()){
    opened="";dialog(t("wallet"),node("p",active()?t("noSelection"):t("stale")),href(t("download"),"https://genoryn.io/download","tx-cta"));return;
  }
  opened=fingerprint();
  const id=quote.id, body=node("div");
  if(!opened){changed();return}
  const until=Math.min(now()+120,quote.expires||now()+120);
  // Exact direction and both atomic amounts for a whole order. Quick is an
  // amount-only RFQ. No arbitrary URL, payout, address, return path or secret.
  const protocol="genoryn-market:"+(id?["order",side,id,quote.gnr,quote.sats,until].join("/"):"quick/"+side+"/"+quote.gnr);
  const launch=href((id?t(side):"Quick Swap")+" · "+t("desktop")+" (β)",protocol,"tx-cta");
  launch.rel="noreferrer";
  launch.onclick=e=>{
    if(!e.isTrusted||!dialogReady()||now()>=until){e.preventDefault();changed();return}
    // A browser cannot attest that a protocol handler started or a trade settled.
    // Never issue a success receipt just because an external link was opened.
    const note=node("p",t("fees"));
    launch.replaceWith(note);
    if(id){watched=id;watch()}
  };
  if(id)pushLine(body,t("selected"),code(id));
  pushLine(body,t(side),qty(quote.gnr)+" GNR");
  pushLine(body,t("price"),number(rate(quote),8)+" sat/GNR");
  pushLine(body,t("before"),qty(quote.sats)+" BTC");
  if(fx)pushLine(body,"USD",dollars(quote.sats*fx/1e8));
  const pieces=[body,node("p",t("reviewOnly"))];
  if(id && Math.abs(delta(quote)-1)>.25)pieces.push(node("b",t(delta(quote)>=2?"higher":"away"),"loss"));
  if(id){
    const url=link(id);
    history.replaceState(null,"","#offer="+id);
    chosen=id;
    if(kind==="qr") pieces.push(qrImg(url,"GNR · "+code(id)),node("p",t("androidHelp")),node("code",url));
    else if(kind==="extension")pieces.push(node("p",t("chromeHelp")),href(t("open"),url,"tx-cta"),node("code",url));
    else pieces.push(node("b","v1.0.83 · "+t("copy")+" → Exchange"),node("p",t("desktopHelp")),launch,action("android",()=>review("qr")),action("chrome",()=>review("extension")));
    pieces.push(action("copy",event=>{
      if(!dialogReady())return;
      navigator.clipboard.writeText(url).then(()=>event.target.textContent=t("copied")).catch(()=>event.target.textContent=url);
    }));
  }else{
    pieces.push(node("p",t("quickHelp")),launch);
    for(const x of quote.parts)pieces.push(node("code",code(x.id)+" · "+qty(x.gnr)+" GNR · "+qty(x.sats)+" BTC"));
  }
  pieces.push(href(t("download")+" ↗","https://genoryn.io/download"));
  dialog(t("review"),...pieces);
}
function parseHash(){
  const m=/^#offer=([a-f0-9]{32}|[a-f0-9]{12}|GNR-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{4})$/i.exec(location.hash);
  if(!m||!orders||instant)return;
  const token=m[1].toLowerCase().replace(/^gnr-/,"").replaceAll("-","");
  const matches=[...orders.buy,...orders.sell].filter(o=>o.id.startsWith(token));
  if(matches.length===1){select(matches[0],true);return}
  chosen=token;
  mode="offer";
}
function clearSelection(){
  chosen="";
  if(location.hash.startsWith("#offer="))history.replaceState(null,"",location.pathname+location.search);
}
function render(){
  renderHeader();renderTicket();renderBook();tape();watch();draw();refreshStudies?.();
}
function reset() {
  data=orders=ref=null;fx=0;render();
}
let first=true;
async function load(){
  if(refreshing || document.hidden)return;
  refreshing=true;
  const ac=new AbortController(), timer=setTimeout(()=>ac.abort(),9000);
  try{
    const res=await fetch("/exchange-snapshot.json",{credentials:"omit",redirect:"error",signal:ac.signal});
    if(!res.ok||!res.headers.get("content-type")?.includes("application/json"))throw Error("unavailable");
    const raw=await res.json(),clock=now();
    let parsed;
    try {parsed=book(raw,clock)} catch {reset();return}
    const reference=valid(raw.price_at)&&raw.price_at>=clock-180&&raw.price_at<=clock+15&&
      raw.market?.reference_price===raw.market?.price?window.GKBook.reference(raw):null;
    const fxTime=raw.fx?.time, usdRate=raw.fx?.USD;
    fx=valid(fxTime)&&fxTime>=clock-1800&&fxTime<=clock+15&&Number.isFinite(usdRate)&&usdRate>0&&usdRate<1e9?usdRate:0;
    data=raw;orders=parsed;ref=reference;
    if(first){parseHash();first=false}
    render();
  }catch{if(!active())reset()}
  finally{clearTimeout(timer);refreshing=false}
}
function group(id,key,fn){
  $(id).onclick=e=>{
    const value=e.target.closest("button")?.dataset[key];
    if(value)fn(value);
  };
}
group("Charts","chart",v=>{chart=v;hover=null;draw()});
group("Intervals","i",v=>{interval=Number(v);cursor=0;hover=null;draw()});
group("Side","side",v=>{side=v;clearSelection();$("Limit").value="";renderTicket();renderBook()});
group("Mode","mode",v=>{mode=v;clearSelection();renderTicket();renderBook()});
group("TradeTabs","list",v=>{listView=v;$("Trades").scrollTop=0;tape()});
// One read-only, local snapshot. There is no account access or browser signing.
const viewCopy={
 en:["Balance","Scan or copy this request into a compatible wallet. Confirm the code on this page. Paste only the encrypted reply.","Display only · Unverified snapshot · No spending access","Disconnect","Invalid or expired reply.","Copy request","Encrypted reply","Spendable","Wallet","Desktop"],
 de:["Guthaben","In der kompatiblen Wallet scannen oder einfügen. Den Code hier abgleichen. Nur die verschlüsselte Antwort einfügen.","Nur Anzeige · Unbestätigte Momentaufnahme · Keine Zahlungen","Trennen","Ungültige oder abgelaufene Antwort.","Anfrage kopieren","Verschlüsselte Antwort","Verfügbar","Wallet","Desktop"],
 fr:["Solde","Scannez ou copiez la demande dans un portefeuille compatible. Vérifiez le code affiché ici. Collez uniquement la réponse chiffrée.","Lecture seule · Aperçu non vérifié · Aucun paiement","Déconnecter","Réponse invalide ou expirée.","Copier la demande","Réponse chiffrée","Disponible","Portefeuille","Ordinateur"],
 es:["Saldo","Escanea o copia la solicitud en una cartera compatible. Compara el código aquí. Pega solo la respuesta cifrada.","Solo lectura · Datos sin verificar · Sin pagos","Desconectar","Respuesta no válida o caducada.","Copiar solicitud","Respuesta cifrada","Disponible","Cartera","Escritorio"],
 pt:["Saldo","Leia ou copie o pedido na carteira compatível. Confira o código aqui. Cole apenas a resposta criptografada.","Só para consulta · Dados não verificados · Sem pagamentos","Desconectar","Resposta inválida ou expirada.","Copiar pedido","Resposta criptografada","Disponível","Carteira","Computador"],
 ru:["Баланс","Отсканируйте или вставьте запрос в совместимый кошелёк. Сверьте код на этой странице. Вставьте только зашифрованный ответ.","Только просмотр · Снимок не проверен · Платежи недоступны","Отключить","Ответ неверен или устарел.","Скопировать запрос","Зашифрованный ответ","Доступно","Кошелёк","Компьютер"],
 tr:["Bakiye","İsteği uyumlu cüzdana taratın veya kopyalayın. Buradaki kodu karşılaştırın. Yalnızca şifreli yanıtı yapıştırın.","Salt okunur · Doğrulanmamış anlık değer · Ödeme yapılamaz","Bağlantıyı kes","Yanıt geçersiz veya süresi doldu.","İsteği kopyala","Şifreli yanıt","Kullanılabilir","Cüzdan","Masaüstü"],
 ja:["残高","対応するウォレットで読み取るかリクエストをコピーし、ここでコードを照合してください。暗号化された応答だけを貼り付けてください。","表示専用 · 未検証の時点残高 · 送金不可","切断","応答が無効か期限切れです。","リクエストをコピー","暗号化された応答","利用可能","ウォレット","デスクトップ"],
 ko:["잔액","호환 지갑에서 요청을 스캔하거나 붙여 넣고 여기 표시된 코드와 대조하세요. 암호화된 응답만 붙여 넣으세요.","조회 전용 · 미검증 잔액 · 송금 불가","연결 해제","응답이 잘못되었거나 만료되었습니다.","요청 복사","암호화된 응답","사용 가능","지갑","데스크톱"],
 "zh-cn":["余额","在兼容钱包中扫描或粘贴请求，核对此页面上的代码。仅粘贴加密回复。","仅供查看 · 未验证的余额快照 · 无支付权限","断开连接","回复无效或已过期。","复制请求","加密回复","可用","钱包","桌面端"],
}[locale]||null;
const [viewTitle,viewHelp,viewRisk,viewEnd,viewError,viewCopyText,viewReply,viewFunds,viewWallet,viewDesktop]=viewCopy||["GNR","QR","β","×","—","Copy","GNRB1","GNR","Wallet","Desktop"];
let localBalance=null,viewSession=null,viewGeneration=0,viewTimer=0;
function cancelPair(){
  viewGeneration++;
  viewSession?.cancel();viewSession=null;
  clearTimeout(viewTimer);
}
function disconnect(){
  cancelPair();
  localBalance=null;
  $("Balance").removeAttribute("aria-pressed");
  $("Balance").querySelector("span").textContent=viewTitle;
  if($("Body").querySelector("[data-funds]")){$("Body").replaceChildren();$("Dialog").close()}
}
function drawBalance(){
  if(!localBalance||localBalance.at<now()-180||localBalance.at>now()+15){disconnect();return}
  const x=localBalance, box=node("div");
  box.dataset.funds="yes";
  pushLine(box,viewFunds,qty(x.gnr)+" GNR");
  if(x.btc!==null)pushLine(box,viewFunds,qty(x.btc)+" BTC");
  if(fiat()&&active()){
    if(ref)pushLine(box,"GNR ≈",dollars(x.gnr/1e8*ref.price*fx/1e8));
    if(x.btc!==null)pushLine(box,"BTC ≈",dollars(x.btc/1e8*fx));
  }
  pushLine(box,t("time"),new Date(x.at*1000).toISOString().slice(11,19)+" UTC");
  pushLine(box,viewWallet,{desktop:viewDesktop,extension:t("chrome"),android:"Android"}[x.source]);
  const end=node("button",viewEnd);end.onclick=disconnect;
  $("Balance").setAttribute("aria-pressed","true");
  $("Balance").querySelector("span").textContent=short(x.gnr)+" GNR";
  dialog(viewTitle,box,node("small",viewRisk),end);
}
async function connectBalance(){
  if(localBalance&&now()-localBalance.at<=180){drawBalance();return}
  disconnect();
  const epoch=viewGeneration;
  dialog(viewTitle,node("p","…"));
  try{
    const pair=await GNRView.begin();
    if(viewGeneration!==epoch||!$("Dialog").open){pair.cancel();return}
    viewSession=pair;
    const copy=node("button",viewCopyText), codeBox=node("code",pair.code,"tx-pair-code");
    const field=node("input"), submit=node("button",t("view"),"tx-cta");
    const error=node("small",null,"loss");
    error.setAttribute("role","status");
    field.placeholder="GNRB1:…";field.id="dxAnswer";field.autocomplete="off";field.spellcheck=false;field.maxLength=518;field.setAttribute("aria-label",viewReply);
    field.type="text";
    field.onpaste=e=>{
      const text=e.clipboardData?.getData("text/plain")||"";
      if(!/^GNRB1:[A-Za-z0-9_-]{512}$/.test(text)){e.preventDefault();error.textContent=viewError}
    };
    submit.disabled=true;
    field.oninput=()=>{submit.disabled=!/^GNRB1:[A-Za-z0-9_-]{512}$/.test(field.value)};
    const stamp=node("small",pair.host+" · "+new Date(pair.expires*1000).toISOString().slice(11,19)+" UTC");
    copy.onclick=async()=>{
      try{await navigator.clipboard.writeText(pair.text);copy.textContent=t("copied")}
      catch{const raw=node("textarea");raw.readOnly=true;raw.value=pair.text;copy.replaceWith(raw);raw.select()}
    };
    submit.onclick=async()=>{
      const reply=field.value;field.value="";submit.disabled=true;
      try{
        const value=await pair.read(reply);
        if(viewGeneration!==epoch||!$("Dialog").open||document.hidden)return;
        cancelPair();localBalance=value;drawBalance();
      }catch{error.textContent=viewError}
    };
    const qr=qrImg(pair.text,"GNR · QR");qr.id="dxPairQR";
    dialog(viewTitle+" · β",node("p",viewHelp),node("small","Desktop · Android · Chrome · β (> 1.0.83)"),qr,stamp,codeBox,copy,node("small",viewReply),field,error,submit,node("small",viewRisk));
    viewTimer=setTimeout(()=>{if(viewSession===pair){cancelPair();dialog(viewTitle,node("p",viewError),action("refresh",connectBalance))}},Math.max(1,pair.expires-now())*1000);
  }catch{if(viewGeneration===epoch)dialog(viewTitle,node("p",viewError))}
}
$("Balance").onclick=connectBalance;
$("Balance").title=viewTitle;
$("Balance").setAttribute("aria-label",viewTitle);
$("Balance").querySelector("span").textContent=viewTitle;
$("Dialog").addEventListener("close",()=>{
  if(!$("Dialog").open){cancelPair();$("Body").replaceChildren()}
});
window.addEventListener("pagehide",disconnect);
document.addEventListener("visibilitychange",()=>{if(document.hidden&&localBalance)disconnect()});
setInterval(()=>{if(localBalance&&(now()-localBalance.at>180||localBalance.at>now()+15))disconnect()},1000);


initWorkspace();
$("Unit").onclick=()=>{usd=!usd;render()};
$("Offline").onclick=()=>{offline=!offline;renderBook()};
$("QuickFilter").onclick=()=>{quickOnly=!quickOnly;renderBook()};
$("Scope").onclick=()=>{maxRows=maxRows?0:30;renderBook()};
$("Best").onclick=()=>{clearSelection();renderTicket();renderBook()};
$("Amount").oninput=$("Limit").oninput=renderTicket;
$("Search").oninput=renderBook;
$("Search").onkeydown=e=>{
  if(e.key!=="Enter")return;
  const matches=[...filtered("buy"),...filtered("sell")];
  if(matches.length===1) select(matches[0],true);
};
$("QR").onclick=()=>review("qr");
$("Copy").onclick=copy;
$("Open").onclick=$("Connect").onclick=()=>review("wallet");
$("Close").onclick=()=>$("Dialog").close();
$("Dialog").onclose=()=>opened="";
$("Now").onclick=()=>{cursor=0;draw()};
function move(sign){
  const end=Math.floor(now()/interval)*interval;
  cursor=(cursor||end)+sign*interval*Math.max(6,Math.floor(($("Canvas").clientWidth-84)/20));
  if(cursor>=end)cursor=0;
  draw();
}
$("Back").onclick=()=>move(-1);
$("Next").onclick=()=>move(1);
$("Expand").onclick=()=>{
  const panel=document.getElementById("history");
  if(document.fullscreenElement)document.exitFullscreen();
  else if(panel.requestFullscreen)panel.requestFullscreen().catch(()=>panel.classList.toggle("expanded"));
  else panel.classList.toggle("expanded");
};
document.addEventListener("keydown",e=>{if(e.key==="Escape")document.getElementById("history").classList.remove("expanded")});
$("Canvas").onpointermove=e=>{hover={x:e.offsetX,y:e.offsetY};draw()};
$("Canvas").onpointerleave=()=>{hover=null;draw()};
window.addEventListener("hashchange",()=>{parseHash();render();if(/^#(how|rules|price)$/.test(location.hash))explain(location.hash.slice(1))});
document.addEventListener("visibilitychange",()=>{if(!document.hidden){if(!active())reset();load()}});
new ResizeObserver(draw).observe($("Plot"));
new MutationObserver(draw).observe(document.documentElement,{attributes:true,attributeFilter:["data-theme"]});
setInterval(()=>{if(!document.hidden)load()},4000);
setInterval(()=>{
  if(!data)return;
  if(!active()){reset();return}
  const expired=orders.buy.some(o=>o.expires<=now())||orders.sell.some(o=>o.expires<=now());
  if(expired){
    orders.buy=orders.buy.filter(o=>o.expires>now());
    orders.sell=orders.sell.filter(o=>o.expires>now());
  }
  const wasFx=fx,wasRef=ref;
  if(fx&&data.fx.time<now()-1800)fx=0;
  if(ref&&data.price_at<now()-180)ref=null;
  if(expired||wasFx!==fx||ref!==wasRef)render();
},1000);
reset();
load();
