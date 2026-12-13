import http from "node:http";
import fs from "node:fs/promises";
import path from "node:path";
import { createRequire } from "node:module";
const require = createRequire(import.meta.url);
const { chromium } = require(process.env.PLAYWRIGHT_DIR || "playwright");
const root = path.resolve("website/dist");
const out = path.resolve("target/design-qa");
await fs.mkdir(out, { recursive: true });
const types = {".html":"text/html",".css":"text/css",".js":"text/javascript",".json":"application/json",".svg":"image/svg+xml",".png":"image/png",".webp":"image/webp",".woff2":"font/woff2"};
const server = http.createServer(async(req,res)=>{
 try{
  let name = decodeURIComponent(new URL(req.url,"http://localhost").pathname);
  if(name.startsWith("/v1/")) {res.writeHead(503,{"Content-Type":"application/json"});res.end('{"error":"offline test"}');return;}
  if(name.endsWith("/")) name+="index.html";
  if(!path.extname(name))name+=".html";
  const dest=path.resolve(root,"."+name);
  if(!dest.startsWith(root+path.sep))throw Error("path");
  const bytes=await fs.readFile(dest);
  res.writeHead(200,{"Content-Type":types[path.extname(dest)]||"application/octet-stream"});res.end(bytes);
 }catch{res.writeHead(404);res.end("not found");}
});
await new Promise(resolve=>server.listen(0,"127.0.0.1",resolve));
const base="http://127.0.0.1:"+server.address().port;
const browser=await chromium.launch({headless:true,channel:"chrome"});
const failures=[], reports=[];
try {
 for(const theme of ["dark","light"]){
  for(const width of [1440,390]){
   const page=await browser.newPage({viewport:{width,height:900},deviceScaleFactor:1,reducedMotion:"reduce"});
   const errors=[];page.on("pageerror",e=>errors.push(e.message));
   await page.addInitScript(theme=>{localStorage.setItem("gk-theme",theme);localStorage.setItem("gk-fx","low");},theme);
   for(const route of ["","download","explorer","docs"]){
    await page.goto(base+"/"+route,{waitUntil:"networkidle"});
    await page.evaluate(()=>document.fonts.ready);
    const result=await page.evaluate(()=>({width:innerWidth,scroll:document.documentElement.scrollWidth,theme:document.documentElement.dataset.theme,heading:document.querySelector("h1")?.textContent.trim(),body:document.body.innerText.length}));
    const label=(route||"home")+"-"+theme+"-"+width;
    await page.screenshot({path:path.join(out,label+".png"),fullPage:false});
    reports.push({label,...result});
    if(result.scroll>width+2)failures.push(label+" horizontal overflow "+result.scroll);
    if(!result.heading||result.body<100)failures.push(label+" missing content");
   }
   failures.push(...errors.map(e=>"JS: "+e));await page.close();
  }
 }
 const page=await browser.newPage({viewport:{width:390,height:844},reducedMotion:"reduce"});
 for(const language of ["de","fr","es","pt","ru","tr","zh-cn","ja","ko"]){
  await page.goto(base+"/"+language+"/",{waitUntil:"networkidle"});
  const excess=await page.evaluate(()=>document.documentElement.scrollWidth-innerWidth);
  if(excess>2)failures.push(language+" mobile overflow "+excess);
 }
 await page.close();
 await fs.writeFile(path.join(out,"report.json"),JSON.stringify({reports,failures},null,2));
 console.log(JSON.stringify({screenshots:reports.length,locales:9,failures,output:out},null,2));
 if(failures.length)process.exitCode=1;
}finally{await browser.close();await new Promise(resolve=>server.close(resolve));}


