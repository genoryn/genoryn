// Run with the project's Playwright installation. No live services, wallet,
// native links, session, or credentials. The only network routes are mocks.
const {chromium,webkit}=require("playwright");
const {readFileSync,existsSync,mkdirSync}=require("node:fs");
const {resolve,join}=require("node:path");
const assert=require("node:assert/strict");
const root=resolve(__dirname,"../.."),out=join(root,"target",process.argv.includes("--v86")?"qa86/web":"terminal-review");
mkdirSync(out,{recursive:true});
const read=f=>readFileSync(join(root,f),"utf8");
const languages=["en","de","es","fr","pt","ru","ja","ko","tr","zh-cn"];
const origin="https://terminal.invalid";
const ts=1797595200;
function snapshot(){
  const offers=[],trades=[];
  for(const [i,base] of [302,298].entries()){
    // The best prices are older than the newest 30 orders on each side.
    for(let j=0;j<35;j++){
      const units=[500,1200,750,275,930,620,1100,365,615,2200,160][(i+j)%11];
      const ask=!i,p=base+(ask?1:-1)*(j<18?j*2:350);
      offers.push({side:ask?"sell_gnr":"buy_gnr",gnr:units*1e8,sats:units*(p>0?p:70),
        online:j!==15,min:j%3===0?50e8:0,id:(123456789+j*256+i).toString(16).padEnd(32,"d"),
        listed:ts-5000-791*(34-j)-241*i,expires:ts+36000+67*j});
    }
  }
  const path=[248,236,253,268,263,254,256,261,277,269,274,259,252,246,258,273,269,280,276,291,289,295,306,294,291,278,282,284,298,304,294,298,301];
  for(let i=1;i<path.length;i++){
    const open=path[i-1],close=path[i];
    [open,Math.min(open,close)-5-i%4,Math.max(open,close)+4+i%5,close].forEach((p,j)=>{
      const units=200+(103*i+173*j)%700;
      trades.push({at:ts-(path.length-i-1)*86400-4*3600+j*3550,gnr:units*1e8,sats:units*p,
        tx:(10123+i*4+j).toString(16).padStart(64,"0")});
    });
  }
  return {now:ts,market:{status:"verified",priced:trades.length,market_status:"moderate",freshness_secs:3750,
    price:300,reference_price:300,change_24h:1.01,algorithm:"gnr-price-3.1"},price_at:ts,
    fx:{time:ts,USD:64750},price_scaled:"300000000",issued:321500e8,trades,offers,pending:[]};
}
function shell(locale,instant=false){
  const flags=languages.map(l=>'<a data-lang="'+l+'" '+(l===locale?'aria-current="true"':'')+'><img width="20" height="15" alt="" src="/assets/flags/'+l+'.svg">'+l+'</a>').join("");
  const nav=read("website/_nav.html").replace("<!--LANG-->",'<div class="nav-lang-menu">'+flags+'</div>');
  return read("website/market.html").replace('lang="en"','lang="'+locale+'"').replace("<!--NAV-->",nav)
    .replace('<body data-page="exchange">',instant?'<body data-page="exchange" class="tx-instant">':'<body data-page="exchange">');
}
async function run(engine,width,height,locale="en",instant=false,fast=false){
  const browser=await engine.launch({headless:true});
  try{
    const page=await browser.newPage({viewport:{width,height},deviceScaleFactor:width<800?2:1,
      offline:true,serviceWorkers:"block",reducedMotion:"reduce",colorScheme:"dark",timezoneId:"UTC"});
    const errors=[];let stale=false;
    page.setDefaultTimeout(4000);
    page.on("pageerror",e=>errors.push(e.message));
    await page.clock.setFixedTime(new Date(ts*1000));
    await page.route("**/*",route=>{
      const req=route.request(),url=new URL(req.url()),p=url.pathname;
      if(req.method()==="GET"&&url.origin===origin){
        if(p==="/")return route.fulfill({contentType:"text/html; charset=utf-8",body:shell(locale,instant)});
        if(p==="/exchange-snapshot.json")return route.fulfill({json:{...snapshot(),now:stale?ts-46:ts}});
        if(p==="/assets/terminal.js"){
          // Capture the final custom-scheme navigation in memory only. Never
          // send a draft or a launch request to a real desktop installation.
          const source=read("website/assets/terminal.js");
          assert.equal(source.split("location.href=uri").length,2);
          return route.fulfill({contentType:"text/javascript",body:source.replace("location.href=uri","window.lastHandoff=uri")});
        }
        if(p==="/assets/gk-order-qr.js")return route.fulfill({path:join(root,"apps/krypton-extension/src/ui/qr.js")});
        if(/^\/(?:site\.css|assets\/[a-z0-9_./-]+\.(?:css|js|woff2|svg|png))$/i.test(p)&&!p.includes("..")){
          for(const dir of ["website","design"]){
            const file=join(root,dir,p);
            if(existsSync(file))return route.fulfill({path:file});
          }
        }
      }
      errors.push("Unexpected request "+url.pathname);return route.abort();
    });
    await page.goto(origin);
    await page.locator("#dxDot.ok").waitFor();
    await page.evaluate(()=>document.fonts.ready);
    const click=s=>page.locator(s).click(),loc=s=>page.locator(s);
    async function fit(step){
      const overflow=await page.evaluate(()=>{
        const bad=new Set();
        const visible=n=>n.offsetWidth&&n.offsetHeight;
        for(const n of document.querySelectorAll("html,body,#desk,.tx-switcher,.tx-switcher>*,.tx-places,.tx-head,.tx-stats>div,.tx-deck,.tx-deck button,.tx-grid,.tx-panel,.tx-scroll,.tx-touch-prices button,.tx-label,.tx-mid,.tx-level,.tx-line,.tx-tape,.mk-field,.tx-level>*,.tx-tape>*,.tx-select,.tx-tabs,.tx-top button")){
          if(!visible(n))continue;
          if(n.scrollWidth>n.clientWidth+2)bad.add((n.id||n.className||n.tagName)+":"+n.scrollWidth+"/"+n.clientWidth);
        }
        for(const n of document.querySelectorAll(".tx-switcher,.tx-deck,.tx-level,.tx-tape")){
          const children=[...n.children].filter(visible);
          for(let i=1;i<children.length;i++){
            if(children[i].getBoundingClientRect().left+1<children[i-1].getBoundingClientRect().right)bad.add("overlap "+n.className);
          }
        }
        return [...bad];
      });
      assert.deepEqual(overflow,[],[engine.name(),width,locale,step,...overflow].join(" "));
    }
    async function contrast(){
      await page.keyboard.press("Tab");
      const minimum=await page.evaluate(()=>{
        const rgb=s=>s.match(/[0-9.]+/g).map(Number);
        const light=channels=>channels.slice(0,3).reduce((sum,c,i)=>{
          const v=c/255;
          return sum+[.2126,.7152,.0722][i]*(v<=.04045?v/12.92:((v+.055)/1.055)**2.4);
        },0);
        let minimum=Infinity;
        const buttons=[...document.querySelectorAll("#dxPanels button")];
        for(const current of buttons){
          current.click();current.focus({preventScroll:true});
          for(const button of buttons){
            const css=getComputedStyle(button);
            const [r,g,b,a=1]=rgb(css.backgroundColor);
            const base=document.documentElement.dataset.theme==="light"?250:0;
            const bg=light([r,g,b].map(c=>c*a+base*(1-a)));
            const fg=light(rgb(css.color));
            minimum=Math.min(minimum,(Math.max(fg,bg)+.05)/(Math.min(fg,bg)+.05));
          }
        }
        buttons[0].click();
        return minimum;
      });
      assert(minimum>=4.5,"Insufficient active/focused navigation contrast "+minimum);
      return minimum;
    }
    async function capture(name){
      if(locale!=="en"||fast||instant&&!name.startsWith("quick"))return;
      await page.mouse.move(1,1);
      await page.evaluate(()=>{
        document.activeElement?.blur();
        // Mark the fixture in the image itself. Production status is unchanged.
        document.getElementById("dxStatus").textContent="Sample data";
      });
      await page.screenshot({path:join(out,"public-"+name+"-"+width+".png"),animations:"disabled"});
    }
    async function checkLadder(){
      for(const [id,side] of [["dxAskRows","sell_gnr"],["dxBidRows","buy_gnr"]]){
        const ask=side==="sell_gnr";
        const expected=snapshot().offers.filter(o=>o.online&&o.side===side)
          .sort((a,b)=>(a.sats/a.gnr-b.sats/b.gnr)*(ask?1:-1)||a.listed-b.listed)
          .slice(0,30).map(o=>o.id);
        const rows=await loc("#"+id).evaluate(el=>{
          const box=el.getBoundingClientRect();
          return [...el.children].map(row=>{
            const rect=row.getBoundingClientRect();
            return {id:row.dataset.id,top:rect.top-box.top,bottom:box.bottom-rect.bottom};
          }).sort((a,b)=>a.top-b.top);
        });
        assert.deepEqual(rows.map(r=>r.id),ask?expected.reverse():expected);
        assert(Math.abs(ask?rows.at(-1).bottom:rows[0].top)<1,id+" must start at the spread");
      }
    }
    async function checkChart(){
      const rect=await loc("#dxCanvas").boundingBox(),values=new Set();
      for(const x of [.06,.3,.6,.8]){
        await page.mouse.move(rect.x+x*rect.width,rect.y+rect.height/2);
        assert(await loc("#dxTip").isVisible());
        assert.deepEqual(await loc("#dxCanvas").boundingBox(),rect,"Hover moved the chart");
        assert.equal(await loc("#dxOHLC span").count(),4);
        assert(await loc("#dxOHLC").evaluate(n=>n.scrollWidth<=n.clientWidth+1&&
          [...n.children].every(v=>v.offsetHeight<=Math.ceil(parseFloat(getComputedStyle(v).lineHeight)))));
        values.add(await loc("#dxOHLC").textContent());
      }
      assert(values.size>1);
      await page.mouse.move(1,1);
      assert.deepEqual(await loc("#dxCanvas").boundingBox(),rect);
    }
    async function checkActivity(){
      assert.equal(await loc("#dxTrades").count(),1);
      assert(await loc("#book #dxBookTab[aria-selected=true]").isVisible());
      await loc("#dxBookTab").press("ArrowRight");
      assert(await loc("#book #dxTradesTab[aria-selected=true]").isVisible());
      assert(await loc("#dxLevels").isHidden());
      assert(await loc("#book #dxTrades .tx-tape a").first().isVisible());
      await fit("recent");await capture("recent");
      await click("#dxPending");
      assert(await loc("#dxTrades .tx-empty").isVisible());
      await click("#dxPending");
      await click("#dxNewest");
      assert(await loc("#dxPending").isHidden());
      assert.equal(await loc("#dxTrades button").first().getAttribute("data-id"),snapshot().offers[34].id);
      await fit("orders");await capture("orders");
      await loc("#dxNewest").press("Home");
      assert(await loc("#dxLevels").isVisible());
      assert(await loc("#recent").isHidden());
    }
    await fit("initial");
    const prefix=locale==="en"?"":"/"+locale;
    assert.equal(await loc("#dxHome").getAttribute("href"),"https://genoryn.io"+prefix+"/");
    assert.equal(await loc("#dxExchange").getAttribute("href"),"https://genoryn.exchange"+(prefix?prefix+"/exchange":"/"));
    assert.equal(await loc("#dxSwap").getAttribute("href"),"https://genoryn.trade"+(prefix?prefix+"/swap":"/"));
    assert.equal(await loc(".tx-places [aria-current]").getAttribute("id"),instant?"dxSwap":"dxExchange");
    const phone=width<=810||(width<=1024&&height<=520);
    if(instant){
      assert.equal(await loc("#book").count(),1);
      assert.equal(await loc("#book").isVisible(),!phone);
      assert.equal(await loc("#dxAlternative").isVisible(),true);
      await page.fill("#dxAmount","500");
      await page.fill("#dxLimit","305");
      assert.equal(await loc("#dxBTC").textContent(),"0.00151 BTC");
      assert.equal(await loc("#dxFills>div").count(),1);
      await fit("quick matched");
      await capture("quick");
      if(!phone&&height>=720&&locale==="en"){
        const overflow=await loc("#ticket").evaluate(el=>el.scrollHeight-el.clientHeight);
        assert(overflow<=1,"ticket exceeds desktop viewport by "+overflow);
      }
      if(locale==="en"&&!fast){
        await click("#dxOpen");await click("#dxBody .tx-cta");
        assert.equal(await page.evaluate(()=>window.lastHandoff),"genoryn-market:quick/buy/50000000000");
        await click("#dxClose");
        await page.fill("#dxAmount","1000");
        assert(await loc("#dxOpen").isDisabled());
        assert(await loc("#dxAlternative").isVisible());
        await page.fill("#dxLimit","301.999999");
        assert(await loc("#dxAlternative").isHidden());
        await page.fill("#dxLimit","305");
        await click("#dxAlternative");
        assert.equal(await loc("#dxSize").textContent(),"500 GNR");
        await click("#dxOpen");await click("#dxBody .tx-cta");
        assert.equal(await page.evaluate(()=>window.lastHandoff),
          "genoryn-market:order/buy/"+snapshot().offers[0].id+"/50000000000/151000/"+(ts+120));
        await click("#dxClose");
      }
      if(phone)await click("#dxInstantNav [data-panel=book]");
      await fit("instant book");await capture("quick-book");
      assert(await loc("#dxTradeTabs").isHidden());
      await checkLadder();
      assert(await loc("#dxAskRows button").count()>0&&await loc("#dxBidRows button").count()>0);
      await loc("#dxBidRows button").first().click();
      assert.equal(await loc("#desk").getAttribute("data-panel"),"order");
      assert.equal(await loc("#dxSide [aria-pressed=true]").getAttribute("data-side"),"sell");
      assert.equal(await loc("#dxSize").textContent(),"1,200 GNR");
      await fit("instant sell order");
      await click("#dxMode [data-mode=quick]");
      await click("#dxSide [data-side=buy]");
    }
    if((instant||width>1024)&&locale==="en"&&!fast){
      const opener=phone?"#dxInstantWallet":"#dxConnect";
      await page.evaluate(()=>{window.lastHandoff=null});
      await loc(opener).evaluate(e=>e.click());
      assert(await loc("#dxDialog").isHidden());
      assert.equal(await page.evaluate(()=>window.lastHandoff),null);
      await click(opener);
      assert(await loc("#dxDialog").isVisible());
      assert.equal(await loc("#dxBody .tx-install").getAttribute("href"),"https://genoryn.io/download");
      await click("#dxBody .tx-cta");
      assert.equal(await page.evaluate(()=>window.lastHandoff),"genoryn-market:open");
      assert(await loc("#dxBody .tx-launch-help").isVisible());
      await click("#dxClose");
    }
    if(phone){
      assert.equal(await loc(".tx-switcher button:visible").count(),0);
      assert.equal(await loc(".tx-switcher a:visible").count(),3);
      if(instant){
        assert.equal(await loc(".tx-head button:visible").count(),0);
        assert.equal(await loc("#dxTouchOptions button:visible").count(),4);
        await page.fill("#dxAmount","500");await page.fill("#dxLimit","305");
        assert.equal(await loc("#dxBTC").textContent(),"0.00151 BTC");
        await capture("quick");
        await click("#dxTouchLearn");assert(await loc("#dxHelp").isVisible());await click("#dxExit");
        await click("#dxTouchLang");assert(await loc("#dxDialog").isVisible());await click("#dxClose");
        await click("#dxTouchTheme");assert.equal(await loc("html").getAttribute("data-theme"),"light");
        await click("#dxTouchTheme");
        await click("#dxMakeTab");assert(await loc("#dxMaker").isVisible());
        await fit("instant maker");
      }
    }
    await capture("exchange");
    if(!instant&&height>520)await checkChart();
    if(!instant&&width>1024&&height>650){
      await checkLadder();
      await checkActivity();
    }
    if(!instant&&width<=1024){
      const panel=name=>click('#dxPanels [data-panel="'+name+'"]');
      if(height>=568){
        const canvas=await loc("#dxCanvas").boundingBox();
        assert(canvas.height>=110,"Chart must have usable space");
        const buy=await loc("#dxTouchBuy").boundingBox(),deck=await loc("#dxPanels").boundingBox();
        assert(buy.y+buy.height<=deck.y+1,[width,locale,"clipped best offer"].join(" "));
        assert.equal(await loc("#dxTouchBuy b").textContent(),"$0.195545");
        assert.equal(await loc("#dxTouchSell b").textContent(),"$0.192955");
        await click("#dxTouchBuy");
        assert.equal(await loc("#desk").getAttribute("data-panel"),"order");
        assert.equal(await loc("#dxSide [aria-pressed=true]").getAttribute("data-side"),"buy");
        assert.equal(await loc("#dxUnitPrice").textContent(),"$0.195545");
        assert.equal(await loc("#dxDialog").isVisible(),false);
        await fit("ask");
        await panel("graph");await click("#dxTouchSell");
        assert.equal(await loc("#dxSide [aria-pressed=true]").getAttribute("data-side"),"sell");
        assert.equal(await loc("#dxUnitPrice").textContent(),"$0.192955");
        await panel("graph");
        await click('#dxCharts [data-chart=depth]');await fit("depth");
        await click('#dxCharts [data-chart=candles]');
      }
      await panel("book");await fit("book");await capture("book");
      await checkLadder();
      assert.equal(await loc(".tx-level.off").count(),0);
      await click("#dxScope");
      await click("#dxOffline");assert.equal(await loc(".tx-level.off").count(),2);
      await click("#dxOffline");await click("#dxScope");
      if(height>=568)for(const s of ["#dxAskRows","#dxBidRows"]){
        const available=await loc(s).evaluate(n=>n.clientHeight/n.firstElementChild.offsetHeight);
        assert(available>=1.8,[width,locale,s,available].join(" "));
      }
      await click(phone?".tx-book .tx-publish:visible":"#dxPost:visible");
      await click('#dxSide [data-side=buy]');
      assert(await loc("#dxTicketBalance").isVisible());
      assert(await loc('#dxMakerSteps [data-pct="100"]').isDisabled());
      await click("#dxMakerRef");await page.fill("#dxMakerAmount","500");await fit("maker");await capture("maker");
      assert.equal(await loc("#dxMakerBTC").inputValue(),"0.0015");
      await click('#dxMode [data-mode=quick]');await page.fill("#dxAmount","500");await fit("quick");
      await panel("book");await checkActivity();
      await panel("info");await fit("info");
      assert.equal(await loc("#dxTouchOptions button:visible").count(),4);
      assert(await loc("#dxPool").isVisible());
      await click("#dxTouchLearn");assert(await loc("#dxHelp").isVisible());await click("#dxExit");
      await click("#dxTouchLang");assert(await loc("#dxDialog").isVisible());await click("#dxClose");
      await capture("options");
      await panel("graph");await click("#dxUnit");await fit("sat");
      await panel("book");await fit("book sat");
      await click("#dxTradesTab");await fit("recent sat");await click("#dxBookTab");
      await panel("graph");
      await page.evaluate(()=>{document.getElementById("history").requestFullscreen=undefined});
      await click("#dxExpand");assert(await loc("#history.expanded").isVisible());
      await click("#dxExpand");assert.equal(await loc("#history.expanded").count(),0);
      const dark=await contrast();
      await panel("info");await click("#dxTouchTheme");await panel("graph");
      assert.equal(await loc("html").getAttribute("data-theme"),"light");
      await fit("light");
      await capture("light");
      const light=await contrast();
      if(locale==="en")console.log("Minimum tab contrast dark / light",dark.toFixed(2),light.toFixed(2));
      if(locale==="en"&&!fast){
        stale=true;
        await page.reload();
        await loc("#dxDot:not(.ok)").waitFor();
        assert(await loc("#dxTouchBuy").isDisabled());
        assert(await loc("#dxTouchSell").isDisabled());
        assert(await loc("#dxMakerReview").isDisabled());
      }
    }
    assert.deepEqual(errors,[]);
    console.log("PASS",engine.name(),width,height,locale,instant?"swap":"exchange");
  }finally{await browser.close()}
}
(async()=>{
  await run(chromium,390,844,"en",true);
  if(process.argv.includes("--v86")){
    await run(chromium,1440,900,"en",true);
    await run(chromium,1280,720,"en",true);
    await run(chromium,1440,900);
  }
  if(process.argv.includes("--quick"))return;
  await run(chromium,390,844);
  await run(webkit,320,568);
  await run(chromium,1600,1080);
  if(process.argv.includes("--all")){
    for(const lang of languages.slice(1))await Promise.all([
      run(chromium,320,568,lang),run(chromium,320,568,lang,true)
    ]);
    await run(webkit,390,844,"fr");
    await run(chromium,844,390,"en",false,true);
    await run(chromium,768,1024,"en",false,true);
    await run(webkit,320,568,"en",true);
    await run(webkit,844,390,"en",true,true);
  }
})().catch(e=>{console.error(e);process.exitCode=1});
