import {valid,rate,book,decimal,preview,wholeAlternative,candles,chartWindow,makerPair,makerAllowed,makerCap,amountString} from "./terminal-math.js";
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
  if(!["graph","book","order","info"].includes(id))return;
  if(id==="order"&&desk.dataset.panel!==id)document.getElementById("ticket").scrollTop=0;
  desk.dataset.panel=id;
  setGroup("Panels","panel",id);
  if(instant)setGroup("InstantNav","panel",id);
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
    $("InstantNav").hidden=false;
    group("InstantNav","panel",choosePanel);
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
  $("Learn").setAttribute("aria-label",t("how"));
  // Use short visual captions on small screens, retaining the full localized
  // names for assistive technology and icon-only landscape navigation.
  const captions={en:["Chart","Book","Trade","More","Language","Theme"],
    de:["Chart","Buch","Handel","Mehr","Sprache","Design"],
    es:["Gráfico","Libro","Operar","Más","Idioma","Tema"],
    fr:["Cours","Carnet","Échange","Plus","Langue","Thème"],
    pt:["Gráfico","Livro","Negociar","Mais","Idioma","Tema"],
    ru:["График","Стакан","Сделка","Ещё","Язык","Тема"],
    tr:["Grafik","Emirler","İşlem","Diğer","Dil","Tema"],
    ja:["チャート","板","取引","その他","言語","テーマ"],
    ko:["차트","호가","거래","더보기","언어","테마"],
    "zh-cn":["行情","挂单","交易","更多","语言","主题"]};
  const tabs=captions[locale]||captions.en;
  for(const [index,button] of [...panelGroup.children].entries()){
    const label=button.querySelector("span");
    button.setAttribute("aria-label",tabs[index]+" · "+label.textContent);
    label.textContent=tabs[index];
  }
  const tools=$("TouchOptions");
  tools.setAttribute("aria-label",tabs[3]);
  if(instant)desk.insertBefore(tools,panelGroup);
  text("TouchLang",tabs[4]);text("TouchTheme",tabs[5]);
  text("TouchBalance",viewTitle);text("TicketBalance",viewTitle);
  $("TouchLearn").onclick=()=>explain();
  $("TouchLang").onclick=$("Lang").onclick;
  $("TouchTheme").onclick=theme;
  $("TouchBalance").onclick=$("TicketBalance").onclick=connectBalance;
  for(const [shortcut,source] of [["TouchLearn","Learn"],["TouchTheme","Theme"],["TouchBalance","Balance"],["TicketBalance","Balance"]]){
    const svg=$(source).querySelector("svg").cloneNode(true);
    svg.setAttribute("aria-hidden","true");
    $(shortcut).prepend(svg);
  }
  if(flag)$("TouchLang").prepend(flag.cloneNode());
  $("Exit").setAttribute("aria-label",t("close"));
  $("Exit").onclick=()=>help.close();
  help.onclose=()=>{if(/^#(how|rules|price)$/.test(location.hash))history.replaceState(null,"",location.pathname+location.search)};
  help.addEventListener("click",e=>{if(e.target===help)help.close()});
  for(const a of desk.querySelectorAll("a[href^='#']")){
    const id=a.getAttribute("href").slice(1);
    if(["price","rules","how"].includes(id))a.onclick=e=>{e.preventDefault();explain(id)};
  }
  group("Panels","panel",choosePanel);
  choosePanel(instant?"order":"graph");
  if(/^#(how|rules|price)$/.test(location.hash))explain(location.hash.slice(1));
  const postTitle=({de:"Angebot erstellen",fr:"Créer une offre",es:"Crear oferta",pt:"Criar oferta",ru:"Создать заявку",tr:"Teklif oluştur",ko:"주문 만들기",ja:"注文を作成","zh-cn":"创建挂单"})[locale]||"Create offer";
  const post=node("button");post.id="dxPost";post.append(node("span","+"),node("span",postTitle));post.title=postTitle;post.setAttribute("aria-label",postTitle);
  $("History").after(post);
  text("Newest",({de:"Neue Orders",fr:"Ordres récents",es:"Órdenes recientes",pt:"Ordens recentes",ru:"Новые заявки",tr:"Son emirler",ja:"新着注文",ko:"최근 주문","zh-cn":"最新挂单"})[locale]||"Recent orders");
  if(!instant)initBookTabs();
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
  initMaker(postTitle);
  post.onclick=composeOffer;
  const inline=node("button",postTitle,"tx-publish");
  inline.onclick=post.onclick;
  document.querySelector(".tx-book .tx-filter").append(inline);
}
const makerWords={
 en:["Keep for fees","Max uses a balance snapshot less the estimated reserve. Your wallet checks fees, available funds and expiry before you publish.","Not enough available after reserve","Choose a price or enter both amounts."],
 de:["Gebührenreserve","Max zieht die geschätzte Reserve vom letzten Kontostand ab. Vor Veröffentlichung prüft die Wallet Gebühren, Guthaben und Laufzeit.","Nach Abzug der Reserve reicht das Guthaben nicht.","Preis wählen oder beide Beträge eingeben."],
 fr:["Réserve de frais","Max déduit la réserve estimée du dernier solde. Le portefeuille vérifie les frais, le solde disponible et la durée avant publication.","Solde insuffisant après réserve","Choisissez un prix ou saisissez les deux montants."],
 es:["Reserva de comisión","Max descuenta la reserva estimada del último saldo. La cartera verifica comisiones, fondos y vencimiento antes de publicar.","Saldo insuficiente tras la reserva","Elige un precio o introduce ambos importes."],
 pt:["Reserva de taxas","Max desconta a reserva estimada do último saldo. A carteira verifica as taxas, os fundos disponíveis e a validade antes da publicação.","Saldo insuficiente após a reserva","Escolha um preço ou indique os dois valores."],
 ru:["На комиссию","Max вычитает примерный резерв из последнего баланса. Кошелёк проверит комиссии, доступные средства и срок до публикации.","Недостаточно средств с учётом резерва","Выберите цену или введите обе суммы."],
 tr:["Ücret payı","Max son bakiyeden tahmini ücret payını düşer. Cüzdan yayımdan önce ücretleri, bakiyeyi ve süreyi kontrol eder.","Ücret payı sonrası bakiye yetersiz","Fiyat seçin veya iki tutarı da girin."],
 ja:["手数料の予備額","Max は直近の残高から予備額の目安を引きます。公開前にウォレットで手数料、利用可能額と期限を確認します。","予備額を引くと残高が不足します","価格を選択するか両方の数量を入力してください。"],
 ko:["수수료 예비금","Max는 최근 잔액에서 예상 예비금을 뺍니다. 등록 전에 지갑에서 수수료, 사용 가능한 잔액과 만료 시간을 확인합니다.","예비금을 뺀 잔액이 부족합니다","가격을 선택하거나 두 금액을 입력하세요."],
 "zh-cn":["预留手续费","Max 从最近一次余额中减去估算的预留金额。发布前，钱包会核对手续费、可用资金和有效期。","扣除预留额后余额不足","选择价格或输入两种金额。"]
};
const [reserveLabel,howMax,notEnough,priceHint]=makerWords[locale]||makerWords.en;
const spendUnit=()=>side==="buy"?"BTC":"GNR";
const freshBalance=()=>localBalance&&localBalance.at>=now()-180&&localBalance.at<=now()+15;
const makerFunds=()=>freshBalance()?localBalance[side==="buy"?"btc":"gnr"]??null:null;
// Snapshot replies exclude commitments but contain no fee quote or note plan.
// Defaults model the desktop single-offer fallback, never a network fee promise.
const defaultReserve=()=>side==="buy"?2200:4*2560;
let makerAnchor="gnr",pinnedLevel=null;
function clearMaker(){
  for(const id of ["MakerAmount","MakerBTC","MakerPrice","MakerReserve"])$(id).value="";
  makerAnchor="gnr";pinnedLevel=null;
  updateMaker();
}
function makerState(){
  const value=id=>$(id).value.trim();
  const gnr=decimal(value("MakerAmount"),8),sats=decimal(value("MakerBTC"),8);
  const funds=makerFunds(), reserve=value("MakerReserve")?decimal(value("MakerReserve"),8):defaultReserve();
  const cap=funds===null?null:makerCap(funds,reserve);
  const price=pinnedLevel&&pinnedLevel.text===value("MakerPrice")?pinnedLevel:
    value("MakerPrice")?decimal(value("MakerPrice"),6):null;
  const q=value("MakerPrice")&&!price?null:makerPair(side,makerAnchor,gnr,sats,price);
  const over=cap!==null&&(!cap||(side==="buy"?sats:gnr)>cap);
  const ok=(!localBalance||freshBalance())&&makerAllowed(q,side,cap)&&q.gnr===gnr&&q.sats===sats;
  return {q,funds,cap,over,ok};
}
function deriveMaker(){
  if($("MakerPrice").value.trim()){
    const {q}=makerState();
    const byAmount=makerAnchor==="gnr";
    $(byAmount?"MakerBTC":"MakerAmount").value=amountString(byAmount?q?.sats:q?.gnr);
  }
  updateMaker();
}
function marketRate(kind){
  if(!active())return null;
  if(kind==="MakerRef")return ref?.price||null;
  const offer=best(side);
  return offer?rate(offer):null;
}
function updateMaker(){
  const {q,funds,cap,over,ok}=makerState();
  const unit=spendUnit(), paired=funds!==null;
  const src=pinnedLevel;
  $("MakerPrice").title=src?qty(src.gnr)+" GNR ↔ "+qty(src.sats)+" BTC":"";
  $("MakerPrice").nextElementSibling.textContent=src?"≈ sat/GNR":"sat/GNR";
  text("MakerFunds",paired?viewFunds+" · "+qty(funds)+" "+unit:unit+" · "+(freshBalance()?t("stale"):dash));
  text("MakerBalance",freshBalance()?viewEnd:viewTitle+" ↗");
  $("MakerBalance").title=freshBalance()?viewEnd:viewHelp;
  $("ReserveBox").hidden=!paired;
  $("MakerReserve").placeholder=amountString(defaultReserve());
  text("ReserveUnit",unit);
  for(const b of $("MakerSteps").children){
    b.disabled=!cap;
    b.title=paired?qty(makerCap(cap,0,Number(b.dataset.pct)))+" "+unit:viewHelp;
  }
  for(const id of ["MakerRef","MakerTop"]){
    const p=marketRate(id), key=id==="MakerRef"?"reference":side==="buy"?"ask":"bid";
    const usable=p&&decimal(p.toFixed(6),6);
    $(id).disabled=!usable;
    text(id,t(key)+" · "+(usable?number(p,6)+" sat":dash));
  }
  $("MakerLeftBox").hidden=!paired;
  text("MakerLeft",paired&&q&&!over?qty(funds-(side==="buy"?q.sats:q.gnr))+" "+unit:dash);
  text("MakerRate",q?number(rate(q),8)+" sat"+(active()&&fx?" · ≈ "+unitUSD(rate(q)):""):dash);
  text("MakerUSD",q&&active()&&fx?"≈ "+dollars(q.sats*fx/1e8):dash);
  const d=q&&active()&&ref?(delta(q)-1)*100:null, far=d!==null&&Math.abs(d)>25;
  text("MakerDiff",d===null?dash:(d>0?"+":"")+number(d,2)+"%");
  $("MakerDiff").classList.toggle("loss",far);
  const bad=!ok&&($("MakerAmount").value&&$("MakerBTC").value||
    $("MakerPrice").value&&!decimal($("MakerPrice").value.trim(),6));
  const notice=over?notEnough:bad?t("invalid"):!ok?priceHint:far?t(d>=100?"higher":"away"):t("fees");
  if($("MakerNote").textContent!==notice)text("MakerNote",notice);
  $("MakerNote").classList.toggle("loss",!!(over||bad||far));
  $("MakerReview").disabled=!ok;
  text("MakerReview",t(side)+" · "+t("review"));
}
const unitUSD=p=>"$"+number(p*fx/1e8,8,2);
function reviewMaker(){
  if(localBalance&&!freshBalance()){disconnect();return}
  const {q,ok}=makerState();
  if(!ok)return;
  const direction=side,until=now()+105;
  opened="";
  const preview=node("div");
  if(localBalance)preview.dataset.funds="yes";
  pushLine(preview,t(direction),qty(q.gnr)+" GNR");
  pushLine(preview,t("total"),qty(q.sats)+" BTC");
  pushLine(preview,t("price"),number(rate(q),8)+" sat/GNR");
  if(active()&&fx)pushLine(preview,"USD ≈",dollars(q.sats*fx/1e8));
  if(active()&&ref){
    const d=(delta(q)-1)*100;
    pushLine(preview,t("reference"),(d>0?"+":"")+number(d,2)+"%");
    if(Math.abs(d)>25)preview.append(node("b",t(d>=100?"higher":"away"),"loss"));
  }else preview.append(node("small",t("reference")+" · "+t("stale")));
  const launch=action("desktop",e=>{
    if(localBalance&&!freshBalance()){disconnect();return}
    const fresh=makerState();
    if(!e.isTrusted||!$("Dialog").open||!launch.isConnected||document.hidden||now()>=until||
       !fresh.ok||direction!==side||q.gnr!==fresh.q.gnr||q.sats!==fresh.q.sats){
      launch.replaceWith(node("p",t("lost")));return;
    }
    requestLaunch("genoryn-market:publish/"+[direction,q.gnr,q.sats,until].join("/"),launch);
  });
  launch.className="tx-cta";
  const guide=action("rules",()=>{$("Dialog").close();explain("rules")});
  dialog($("MakeTab").textContent,preview,node("small",howMax),node("p",t("reviewOnly")),launch,guide,installLink());
}
function initMaker(title){
  text("MakeTab",title);text("ReserveLabel",reserveLabel+" ≈");text("MakerHow",howMax);
  $("MakerBalance").onclick=()=>localBalance?disconnect():connectBalance();
  for(const id of ["MakerAmount","MakerBTC","MakerPrice"]){
    $(id).oninput=()=>{
      if(id==="MakerPrice")pinnedLevel=null;
      else makerAnchor=id==="MakerAmount"?"gnr":"btc";
      deriveMaker();
    };
  }
  $("MakerReserve").oninput=updateMaker;
  group("MakerSteps","pct",pct=>{
    const value=makerCap(makerState().cap,0,Number(pct));
    if(!value)return;
    makerAnchor=side==="buy"?"btc":"gnr";
    $(side==="buy"?"MakerBTC":"MakerAmount").value=amountString(value);
    deriveMaker();
  });
  for(const id of ["MakerRef","MakerTop"])$(id).onclick=()=>{
    const p=marketRate(id);
    const price=p&&decimal(p.toFixed(6),6);
    if(!price)return;
    const value=amountString(price,6),level=id==="MakerTop"?best(side):null;
    pinnedLevel=level?{gnr:level.gnr,sats:level.sats,text:value}:null;
    $("MakerPrice").value=value;
    deriveMaker();
  };
  $("MakerReview").onclick=reviewMaker;
}
function composeOffer(){
  clearSelection();mode="maker";choosePanel("order");renderTicket();renderBook();
  document.getElementById("ticket").scrollTop=0;
  $("MakerPrice").focus({preventScroll:true});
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
let data=null, orders=null, ref=null, fx=0, usd=true, side="buy", mode="maker", chosen="", maxRows=30;
let offline=false, quickOnly=false, listView="book", chart="candles", interval=86400, days=31, cursor=0, hover=null;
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
  const rows=(orders?.[key]||[]).filter(o=>o.expires>now()&&(offline||o.online)&&(!quickOnly||o.min)&&(!query||o.id.startsWith(query)));
  // book() returns the best executable prices first. The ask pane grows
  // upwards from the spread. Only the recent orders tab sorts by time.
  return maxRows&&!query?rows.slice(0,maxRows):rows;
}
function renderBook(){
  if(instant)text("OnlineCount",active()?orders.buy.filter(eligible).length+orders.sell.filter(eligible).length:dash);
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
      row.addEventListener("click",()=>pickVisible(o));
      fragment.append(row);
    }
    const top=target.scrollTop, focused=target.contains(document.activeElement)?document.activeElement.dataset.id:null;
    target.replaceChildren(fragment);target.scrollTop=top;
    if (focused) [...target.children].find(n=>n.dataset.id===focused)?.focus({preventScroll:true});
  }
  const a=best("buy"),b=best("sell");
  // These shortcuts only open the public offer details. If an offer expires
  // between paint and tap, never silently substitute a different offer.
  for(const [id,o] of [["TouchBuy",a],["TouchSell",b]]){
    const button=$(id);
    button.disabled=!active()||!o;
    button.querySelector("b").textContent=button.disabled?dash:price(rate(o));
    button.onclick=()=>{
      if(!o||!active()||!eligible(o))return;
      select(o,true);
    };
  }
  text("Mark",ref?price(ref.price):dash);
  text("Spread",t("spread")+" "+(a&&b?number((rate(a)/rate(b)-1)*100,2)+"%":dash));
}
function pickVisible(o){
  const key=o.side==="sell_gnr"?"buy":"sell";
  const current=orders?.[key].find(x=>x.id===o.id);
  if(!active()||!current||current.expires<=now()||current.gnr!==o.gnr||current.sats!==o.sats){
    dialog(t("refresh"),node("p",t("lost")));return;
  }
  select(current,true);
}
function select(o,scroll){
  const direction=o.side==="sell_gnr"?"buy":"sell";
  if(side!==direction)clearMaker();
  chosen=o.id;side=direction;mode="offer";
  history.replaceState(null,"","#offer="+chosen);
  renderTicket();renderBook();
  if(scroll)choosePanel("order");
}
function renderTicket(){
  setGroup("Side","side",side);setGroup("Mode","mode",mode);
  const single=mode==="offer", buying=side==="buy";
  const creating=mode==="maker";
  $("Maker").hidden=!creating;
  $("Quick").hidden=mode!=="quick";$("Single").hidden=!single;
  $("Open").hidden=$("Warn").hidden=creating;
  document.querySelector("#ticket .tx-summary").hidden=creating;
  document.querySelector("#ticket .tx-tools").hidden=creating;
  if(instant){
    document.querySelector("#ticket h2").textContent=creating?$("MakeTab").textContent:single?t("details"):"Quick Swap";
    $("Mode").querySelector("[data-mode=offer]").textContent=chosen?t("selected"):t("best");
  }
  if(creating){
    quote=null;
    for(const k of ["Open","Copy","QR"])$(k).disabled=true;
    updateMaker();return;
  }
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
    const band=data?.market?.status==="verified"&&data.market.depth!=="thin"?20:10;
    const alternative=$("Alternative"),fills=$("Fills");
    fills.hidden=true;fills.replaceChildren();
    alternative.hidden=true;
    alternative.onclick=null;
    if(!want||(limit&&!max))warn=$("Amount").value?t("invalid"):t("quickNote");
    else if(!ref||!active()||data.market?.volatile===true)warn=t("stale");
    else{
      quote=preview(orders[side].filter(eligible),buying,want,ref.scaled,band,max);
      warn=quote?t("quickNote"):t("noMatch");
    }
    text("Parts",quote?t("parts")+" · "+quote.parts.length+"   /   "+price(rate(quote))+" / GNR":t("parts")+" · —");
    // Offer the exact terms of a real, whole listing. Only a new click
    // changes modes. Never convert a failed quick request automatically.
    if(instant&&quote){
      fills.hidden=false;
      for(const part of quote.parts){
        const row=node("div");
        row.append(node("span",qty(part.gnr)+" GNR"),node("b",qty(part.sats)+" BTC"));
        row.title=code(part.id);
        fills.append(row);
      }
    }
    if(!quote&&(want||instant&&!$("Amount").value.trim())&&active()&&(!limit||max)){
      const other=wholeAlternative(orders[side],buying,want||2100000000000000,max,now());
      if(other){
        alternative.hidden=false;
        alternative.replaceChildren(node("span",t(want?"details":buying?"ask":"bid")+" ↗"),node("b",qty(other.gnr)+" GNR · "+price(rate(other))));
        alternative.title=code(other.id)+" · "+qty(other.sats)+" BTC";
        alternative.onclick=()=>pickVisible(other);
      }
    }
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
function initBookTabs(){
  const tabs=[...$("TradeTabs").children], recent=document.getElementById("recent");
  $("Levels").setAttribute("role","tabpanel");
  $("Levels").setAttribute("aria-labelledby","dxBookTab");
  function show(view){
    listView=view;
    const selected=view==="pending"?"trades":view;
    for(const tab of tabs){
      const active=tab.dataset.list===selected;
      tab.setAttribute("aria-selected",String(active));
      tab.tabIndex=active?0:-1;
      if(active&&selected!=="book")recent.setAttribute("aria-labelledby",tab.id);
    }
    $("Levels").hidden=selected!=="book";
    recent.hidden=selected==="book";
    $("Pending").hidden=selected!=="trades";
    $("Pending").setAttribute("aria-pressed",String(view==="pending"));
    $("Trades").scrollTop=0;
    tape();
  }
  group("TradeTabs","list",show);
  $("TradeTabs").onkeydown=e=>{
    const i=tabs.indexOf(e.target);
    const next={ArrowLeft:(i+tabs.length-1)%tabs.length,ArrowRight:(i+1)%tabs.length,Home:0,End:tabs.length-1}[e.key];
    if(next===undefined)return;
    e.preventDefault();
    show(tabs[next].dataset.list);
    tabs[next].focus();
  };
  $("Pending").onclick=()=>show(listView==="pending"?"trades":"pending");
  show("book");
}
function tape(){
  if(listView==="book")return;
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
  const {count,start}=chartWindow(days,interval,end,bars[0]?.at);
  $("Span").value=String(days);
  $("Span").title=days?new Intl.NumberFormat(locale,{style:"unit",unit:"day",unitDisplay:"long"}).format(days):t("allRows");
  $("Back").disabled=!bars.length||start<=bars[0].at;
  $("Next").disabled=$("Now").disabled=!cursor;
  const oldest=orders?.trades[0]?.at;
  const coverage=!depth&&oldest&&(!days||oldest>start||orders.trades.length>=2000)
    ?" · "+t("from")+" "+new Date(Math.max(start,oldest)*1000).toISOString().slice(0,10):"";
  text("ChartInfo",(depth?t("depthInfo"):fiat()?t("converted"):t("verified"))+" · UTC"+coverage);
  plot({canvas:$("Canvas"),bars,depth,prices:[orders?.sell||[],orders?.buy||[]],end,interval,count,
    scale:fiat(),hover,t,qty:short,timestamp,label:p=>fiat()?unit(p):number(p,3),
    setReadout:(title,value)=>{
      if(Array.isArray(title))$("OHLC").replaceChildren(...title.map(v=>node("span",v)));
      else text("OHLC",title);
      const tip=$("Tip");tip.hidden=!value;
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
  $("Dialog").scrollTop=0;
}
function action(key,fn){
  const b=node("button",t(key));b.onclick=fn;return b;
}
function href(value,url,cls){
  const a=node("a",value,cls);a.href=url;return a;
}
const launchLabels={
  en:["If the wallet stays closed, open Genoryn Krypton from Start or install the latest Windows version. Portable copies may need a manual launch.","Open the wallet without sending a trade request. Confirm trades only in the desktop wallet."],
  de:["Öffnet sich die Wallet nicht, starte Genoryn Krypton über das Startmenü oder installiere die neueste Windows-Version. Portable Versionen bei Bedarf manuell starten.","Die Wallet öffnet sich ohne Handelsanfrage. Bestätige Transaktionen nur in der Desktop-Wallet."],
  fr:["Si le portefeuille reste fermé, lancez Genoryn Krypton depuis le menu Démarrer ou installez la dernière version Windows. Lancez la version portable manuellement si nécessaire.","Ouvrir le portefeuille sans demande d’échange. Confirmez les échanges uniquement dans le portefeuille de bureau."],
  es:["Si no se abre la cartera, inicia Genoryn Krypton desde Inicio o instala la última versión de Windows. La versión portátil puede requerir inicio manual.","Abre la cartera sin enviar una orden. Confirma los intercambios solo en la cartera de escritorio."],
  pt:["Se a carteira não abrir, inicie o Genoryn Krypton pelo menu Iniciar ou instale a versão mais recente para Windows. Abra a versão portátil manualmente se necessário.","Abrir a carteira sem enviar uma ordem. Confirme as trocas apenas na carteira para computador."],
  ru:["Если кошелёк не открывается, запустите Genoryn Krypton из меню «Пуск» или установите новую версию для Windows. Переносную версию можно запустить вручную.","Открыть кошелёк без заявки. Подтверждайте обмен только в кошельке на компьютере."],
  tr:["Cüzdan açılmazsa Başlat menüsünden Genoryn Krypton’u çalıştırın veya Windows için en son sürümü yükleyin. Taşınabilir sürümü elle başlatmanız gerekebilir.","Cüzdanı emir göndermeden açın. İşlemleri yalnızca masaüstü cüzdanında onaylayın."],
  ja:["ウォレットが開かない場合は、スタートメニューから Genoryn Krypton を起動するか、Windows 最新版をインストールしてください。ポータブル版は手動で起動できます。","注文を送らずにウォレットを開きます。取引はデスクトップ版ウォレットでのみ承認してください。"],
  ko:["지갑이 열리지 않으면 시작 메뉴에서 Genoryn Krypton을 실행하거나 최신 Windows 버전을 설치하세요. 포터블 버전은 직접 실행해야 할 수 있습니다.","주문을 보내지 않고 지갑을 엽니다. 거래는 데스크톱 지갑에서만 승인하세요."],
  "zh-cn":["如果钱包未打开，请从开始菜单启动 Genoryn Krypton 或安装最新 Windows 版。便携版可能需要手动启动。","打开钱包，无需发送交易请求。仅在桌面钱包中确认交易。"]
};
const [manualLaunch,openOnly]=launchLabels[locale]||launchLabels.en;
function installLink(){
  return href(t("download")+" ↗","https://genoryn.io"+(viewCopy&&locale!=="en"?"/"+locale:"")+"/download","tx-install");
}
// Never infer a successful launch from focus changes or an elapsed timer.
// Show manual recovery on the same screen, and leave the retry button in place.
function requestLaunch(uri,button){
  if(document.hidden||!$("Dialog").open||!$("Body").contains(button))return;
  if(!$("Body").querySelector(".tx-launch-help")){
    const status=node("p",manualLaunch,"tx-launch-help");
    status.setAttribute("role","status");
    button.after(status);
  }
  try{location.href=uri}catch{/* A blocked custom scheme still leaves the manual instructions. */}
}
function openWallet(event){
  if(!event.isTrusted||document.hidden)return;
  opened="";
  const launch=action("desktop",e=>{if(e.isTrusted)requestLaunch("genoryn-market:open",launch)});
  launch.className="tx-cta";
  const manual=node("p",manualLaunch,"tx-launch-help");
  dialog(t("wallet"),node("p",openOnly),launch,manual,installLink(),node("small",t("reviewOnly")));
  if(/Windows NT/i.test(navigator.userAgent))requestLaunch("genoryn-market:open",launch);
}
function dialogReady(){
  if(!opened||opened!==fingerprint()||quote?.expires<=now()){changed();return false}
  return true;
}
function copy(){
  if(!quote?.id||!active())return;
  const url=link(quote.id);
  Promise.resolve().then(()=>navigator.clipboard.writeText(url)).then(()=>{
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
  const launch=node("button",(id?t(side):"Quick Swap")+" · "+t("desktop"),"tx-cta");
  launch.onclick=e=>{
    if(!e.isTrusted||!dialogReady()||now()>=until){e.preventDefault();changed();return}
    // A browser cannot attest that a protocol handler started or a trade settled.
    // Never issue a success receipt just because an external link was opened.
    requestLaunch(protocol,launch);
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
    else pieces.push(node("p",t("desktopHelp")),launch,action("android",()=>review("qr")),action("chrome",()=>review("extension")));
    pieces.push(action("copy",event=>{
      if(!dialogReady())return;
      Promise.resolve().then(()=>navigator.clipboard.writeText(url)).then(()=>event.target.textContent=t("copied")).catch(()=>dialog(t("copy"),node("code",url)));
    }));
  }else{
    pieces.push(node("p",t("quickHelp")),launch);
    for(const x of quote.parts)pieces.push(node("code",code(x.id)+" · "+qty(x.gnr)+" GNR · "+qty(x.sats)+" BTC"));
  }
  pieces.push(installLink());
  dialog(t("review"),...pieces);
}
function parseHash(){
  const m=/^#offer=([a-f0-9]{32}|[a-f0-9]{12}|GNR-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{4})$/i.exec(location.hash);
  if(!m||!orders)return;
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
$("Span").setAttribute("aria-label",t("chart")+" · "+t("from")+" / "+t("to"));
$("Span").onchange=()=>{
  days=Number($("Span").value);
  interval=days===1?3600:days===7?14400:86400;
  cursor=0;hover=null;draw();
};
group("Intervals","i",v=>{
  interval=Number(v);
  days=interval<14400?1:interval===14400?7:31;
  cursor=0;hover=null;draw();
});
group("Side","side",v=>{if(side!==v)clearMaker();side=v;clearSelection();$("Limit").value="";renderTicket();renderBook()});
group("Mode","mode",v=>{mode=v;clearSelection();renderTicket();renderBook()});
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
  if(localBalance){localBalance=null;clearMaker()}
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
        cancelPair();localBalance=value;updateMaker();drawBalance();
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
window.addEventListener("pagehide",()=>{disconnect();clearMaker()});
document.addEventListener("visibilitychange",()=>{if(document.hidden&&localBalance)disconnect()});
setInterval(()=>{if(localBalance&&(now()-localBalance.at>180||localBalance.at>now()+15))disconnect()},1000);


initWorkspace();
for(const id of ["Connect","InstantWallet","MobileWallet"]){
  $(id).setAttribute("aria-haspopup","dialog");
  $(id).onclick=openWallet;
}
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
$("Open").onclick=()=>{
  if(mode!=="maker"){review("wallet");return}
  if(makerState().ok)reviewMaker();else composeOffer();
};
$("Close").onclick=()=>$("Dialog").close();
$("Dialog").onclose=()=>opened="";
$("Now").onclick=()=>{cursor=0;draw()};
function move(sign){
  const end=Math.floor(now()/interval)*interval;
  cursor=(cursor||end)+sign*days*86400;hover=null;
  if(cursor>=end)cursor=0;
  draw();
}
$("Back").onclick=()=>move(-1);
$("Next").onclick=()=>move(1);
$("Expand").onclick=()=>{
  const panel=document.getElementById("history");
  if(panel.classList.contains("expanded"))panel.classList.remove("expanded");
  else if(document.fullscreenElement)document.exitFullscreen();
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
