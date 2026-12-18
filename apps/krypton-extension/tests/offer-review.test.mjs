import assert from "node:assert/strict";
import { test } from "node:test";
import { host } from "../src/host.js";
import { offerId, publicOffer, offerAmounts, readOffer } from "../src/ui/offer-review.js";

const id = "0123456789abcdef0123456789abcdef";
const origin = "https://genoryn.io/exchange";
const link = origin + "#offer=" + id;
const now = Math.floor(Date.now() / 1000);
const sell = { id, network:"mainnet", btc_network:"main", side:"sell_gnr", backed:true,
  deposited:false, online:true, seen:now-5, expires:now+3600, gnr:50000000000, sats:160000 };
const board = { now, offers:[sell] };

test("only canonical exchange links pass, never origins, calls, abbreviated or altered IDs", () => {
  for (const base of [origin, "https://genoryn.exchange/", "https://genoryn.trade/"])
    assert.equal(offerId(base + "#offer=" + id), id);
  for (const text of [null, {}, id, link.slice(0,-1), link+"a", link+"\n", " "+link,
    link.replace("io/", "io.example/"), link.replace("io/","io@evil.com/"),
    link.replace("io/", "io:443/"), link.replace("https:","http:"), link.replace("io/", "io\\"),
    link.replace("exchange", "exchange?amount=1"), link.replace(id, id.toUpperCase()),
    link+"&approve=true", link.replace("#", "%23"), link.replace("exchange", "pay")])
    assert.equal(offerId(text), null, String(text));
});

test("match the exact funded side, amount bounds, network, liveness and display direction", () => {
  const buy = publicOffer(board, id, now);
  assert.equal(buy.buy, true);
  assert.deepEqual(offerAmounts(buy), { gnr:"500", btc:"0.0016", price:"320" });
  const row = patch => publicOffer({ now, offers:[{...sell, ...patch}] }, id, now);
  assert.equal(row({side:"buy_gnr", backed:false, deposited:true}).buy, false);
  for (const patch of [{id:id.toUpperCase()}, {network:"devnet"}, {btc_network:"test"},
    {side:"buy_gnr"}, {side:"unsupported",deposited:true}, {backed:false}, {backed:1}, {online:"true"},
    {online:false}, {expires:now+900}, {expires:now+366*86400+61}, {seen:now-181}, {seen:now+31},
    {gnr:null}, {gnr:1.5}, {gnr:2100000000000001}, {gnr:0}, {sats:9999}, {sats:100000000001}, {sats:"10000"}])
    assert.equal(row(patch), null, JSON.stringify(patch));
  for (const patch of [{now:now-91},{now:now+31},{offers:[]},{offers:[sell,sell]},
    {offers:[sell,{id:id.toUpperCase()}]}, {offers:[sell,...Array(2048).fill(null)]}])
    assert.equal(publicOffer({...board, ...patch}, id, now), null);
  assert.deepEqual(offerAmounts(row({gnr:1,sats:100000000000})),
    {gnr:"0.00000001",btc:"1000",price:"10000000000000000000"});
  assert.equal(offerAmounts(row({gnr:2100000000000000,sats:10000})).price,"0.00047619");
});

test("one fixed GET after consent, no order ID, callback or payment data in the request", async () => {
  const http = host.http, sent = [];
  host.http = async request => {
    sent.push(request);
    return {status:200,body:new TextEncoder().encode(JSON.stringify(board))};
  };
  try {
    assert.equal(await readOffer(id+"x"), null);
    assert.equal((await readOffer(id)).id, id);
    assert.deepEqual(sent,[{url:"https://genoryn.io/v1/swap/offers",timeout:6500,maxBytes:2097152}]);
    host.http = async () => ({status:302,body:new TextEncoder().encode(JSON.stringify(board))});
    assert.equal(await readOffer(id),null);
    host.http = async () => { throw Error("offline"); };
    assert.equal(await readOffer(id),null);
  } finally { host.http = http; }
});
