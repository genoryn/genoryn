// Voluntary, short-lived display of amounts. This code cannot sign a payment.
// A request is not proof of origin. Compare the fingerprint in your own browser.
(() => {
  "use strict";
  const web = globalThis.crypto;
  const bytes = text => new TextEncoder().encode(text);
  const now = () => Math.floor(Date.now()/1000);
  const hosts = {e:"genoryn.exchange", t:"genoryn.trade"};
  const algorithm = {name:"RSA-OAEP",hash:"SHA-256"};
  const hex = a => Array.from(new Uint8Array(a), n=>n.toString(16).padStart(2,"0")).join("");
  function requireValue(ok) {
    if(!ok) throw new Error("Invalid or expired preview");
  }
  function encode(buf) {
    return btoa(String.fromCharCode(...new Uint8Array(buf))).replaceAll("+","-").replaceAll("/","_").replace(/=+$/,"");
  }
  function decode(s) {
    const a=Uint8Array.from(atob(s.replaceAll("-","+").replaceAll("_","/")),c=>c.charCodeAt(0));
    requireValue(encode(a)===s);
    return a;
  }
  async function parse(text) {
    requireValue(typeof text==="string" && text.length<800 &&
      /^GNRV1:[et]:[1-9]\d{9}:[a-f0-9]{32}:[A-Za-z0-9_-]{550,580}$/.test(text));
    const [,site,end,nonce,pub]=text.split(":");
    const expires=Number(end);
    requireValue(expires>now()&&expires<=now()+195);
    const key=await web.subtle.importKey("spki",decode(pub),algorithm,true,["encrypt"]);
    requireValue(key.algorithm.modulusLength===3072 && hex(key.algorithm.publicExponent)==="010001" &&
      encode(await web.subtle.exportKey("spki",key))===pub);
    const id=hex(await web.subtle.digest("SHA-256",bytes(text))).slice(0,10).toUpperCase();
    return {host:hosts[site],site,expires,nonce,key,code:id.slice(0,5)+"-"+id.slice(5)};
  }
  async function request(text) {
    const {host,code,expires}=await parse(text);
    return {host,code,expires};
  }
  function amount(x) {
    requireValue((typeof x==="number"||typeof x==="string")&&/^(0|[1-9]\d{0,15})$/.test(String(x))&&Number.isSafeInteger(Number(x))&&Number(x)<=2100000000000000);
    return Number(x);
  }
  async function seal(text,source,gnr,btc=null) {
    const {site,expires,nonce,key}=await parse(text);
    requireValue(["desktop","android","extension"].includes(source)&&(btc===null||source==="desktop"));
    const at=now();
    requireValue(at<expires);
    const msg=["GNRB1",site,expires,nonce,source,at,amount(gnr),btc===null?"-":amount(btc)].join(":");
    const result=await web.subtle.encrypt({name:"RSA-OAEP"},key,bytes(msg));
    requireValue(now()<expires);
    return "GNRB1:"+encode(result);
  }
  async function begin() {
    const site=Object.keys(hosts).find(k=>globalThis.location?.origin==="https://"+hosts[k]);
    requireValue(site);
    const pair=await web.subtle.generateKey({...algorithm,modulusLength:3072,publicExponent:new Uint8Array([1,0,1])},false,["encrypt","decrypt"]);
    const pub=encode(await web.subtle.exportKey("spki",pair.publicKey));
    const started=now(),expires=started+180,nonce=hex(web.getRandomValues(new Uint8Array(16)));
    const text=["GNRV1",site,expires,nonce,pub].join(":");
    const {code,host}=await request(text);
    let key=pair.privateKey, busy=false;
    return {text,code,host,expires,cancel(){key=null},async read(answer) {
      requireValue(key&&!busy&&now()<expires&&typeof answer==="string"&&/^GNRB1:[a-zA-Z0-9_-]{512}$/.test(answer));
      busy=true;
      try {
        const result=await web.subtle.decrypt({name:"RSA-OAEP"},key,decode(answer.slice(6)));
        const data=new TextDecoder("utf-8",{fatal:true}).decode(result);
        const fields=data.split(":");
        const [kind,where,end,id,source,at,gnr,btc]=fields;
        requireValue(fields.length===8&&kind==="GNRB1"&&where===site&&end===String(expires)&&id===nonce&&
          ["android","desktop","extension"].includes(source)&&/^\d{10}$/.test(at)&&
          Number(at)>=started-15&&Number(at)<expires&&Number(at)<=now()+15&&
          (btc==="-"||source==="desktop")&&key&&now()<expires&&now()>=started-15);
        const snapshot={source,at:Number(at),gnr:amount(gnr),btc:btc==="-"?null:amount(btc)};
        key=null;
        return snapshot;
      } finally {busy=false}
    }};
  }
  Object.defineProperty(globalThis,"GNRView",{value:Object.freeze({request,seal,begin})});
})();
