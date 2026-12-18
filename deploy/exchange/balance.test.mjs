import {test} from "node:test";
import {qrSvg} from "../../apps/krypton-extension/src/ui/qr.js";
import assert from "node:assert/strict";
import {webcrypto} from "node:crypto";
import {readFileSync} from "node:fs";
import {runInNewContext} from "node:vm";

function client(origin) {
  let clock=1797608400;
  const sandbox={crypto:webcrypto,location:{origin},atob,btoa,TextEncoder,TextDecoder,Date:{now:()=>clock*1000}};
  runInNewContext(readFileSync(new URL("../../design/assets/balance-view.js",import.meta.url),"utf8"),sandbox);
  return {api:sandbox.GNRView,tick:s=>{clock+=s}};
}

test("a request only originates on one of the two secure trading origins",async()=>{
  for(const host of ["https://genoryn.trade.invalid","http://genoryn.exchange","https://genoryn.io","https://genoryn.exchange:444"]){
    await assert.rejects(client(host).api.begin());
  }
});

test("local desktop and browser previews use exact spendable atoms and one-use challenges",async()=>{
  const {api}=client("https://genoryn.exchange");
  for(const source of ["desktop","extension","android"]){
    const pair=await api.begin();
    // Keep the Android parser and the web QR rendered at whole-module widths in sync.
    assert.equal(pair.text.length,615);
    const svg=qrSvg(pair.text);
    assert.match(svg,/viewBox="0 0 93 93"/);
    const css=readFileSync(new URL("../../website/assets/workspace.css",import.meta.url),"utf8");
    const widths=Array.from(css.matchAll(/#dxPairQR\s*\{\s*width:\s*(\d+)px/g),m=>Number(m[1]));
    assert.ok(widths.length>=2&&widths.every(w=>w>=186&&w%93===0));
    const details=await api.request(pair.text);
    assert.equal(details.host,"genoryn.exchange");
    assert.match(details.code,/^[0-9A-F]{5}-[0-9A-F]{5}$/);
    assert.equal(details.code,pair.code);
    const sats=source==="desktop"?2100000000000000:null;
    const reply=await api.seal(pair.text,source,123456789,sats);
    assert.match(reply,/^GNRB1:[A-Za-z0-9_-]{512}$/);
    const preview=await pair.read(reply);
    assert.deepEqual([preview.source,preview.gnr,preview.btc],[source,123456789,sats]);
    await assert.rejects(pair.read(reply));
  }
});

test("tampering, crossing origins, swapping browser requests and concurrent reuse fail closed",async()=>{
  const {api}=client("https://genoryn.trade");
  const a=await api.begin(), b=await api.begin();
  const answer=await api.seal(a.text,"desktop",0,0);
  await assert.rejects(b.read(answer));
  const changed=answer.slice(0,15)+(answer[15]==="K"?"X":"K")+answer.slice(16);
  await assert.rejects(a.read(changed));
  await assert.rejects(a.read(await api.seal(a.text.replace(":t:",":e:"),"desktop",1,0)));
  const results=await Promise.allSettled([a.read(answer),a.read(answer)]);
  assert.equal(results.filter(r=>r.status==="fulfilled").length,1);
  b.cancel();await assert.rejects(b.read(await api.seal(b.text,"android",0)));
});

test("expired, malformed, negative or unsafe values are refused", async()=>{
  const {api,tick}=client("https://genoryn.trade");
  const a=await api.begin();
  for(const invalid of [a.text+" ",a.text.slice(0,-10),a.text.replace(":t:",":a:"),a.text.replace(/:\d{10}:/,":9999999999:")]){
    await assert.rejects(api.request(invalid));
  }
  for(const value of [-1,1.2,2**54,null,"1e9","-0"," 1",2100000000000001]){
    await assert.rejects(api.seal(a.text,"desktop",value));
  }
  await assert.rejects(api.seal(a.text,"extension",1,100));
  const r=await api.seal(a.text,"android",532);
  tick(181);
  await assert.rejects(api.request(a.text));await assert.rejects(a.read(r));
});
