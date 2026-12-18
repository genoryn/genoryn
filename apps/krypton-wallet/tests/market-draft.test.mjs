import test from "node:test";
import assert from "node:assert/strict";
import {readFileSync} from "node:fs";
const url=new URL("../../../website/assets/terminal-math.js",import.meta.url);
const {makerPair,makerAllowed,makerCap,amountString,decimal}=await import("data:text/javascript;base64,"+readFileSync(url).toString("base64"));

test("the web offer uses exact wallet units, with or without a unit price",()=>{
  const pair={gnr:50000000000,sats:150000};
  for(const side of ["buy","sell"]){
    assert.deepEqual(makerPair(side,"gnr",pair.gnr,null,300000000),pair);
    assert.deepEqual(makerPair(side,"btc",null,pair.sats,300000000),pair);
    assert.deepEqual(makerPair(side,"btc",pair.gnr,pair.sats,null),pair);
    assert.equal(makerAllowed(pair,side),true);
  }
  assert.equal(makerPair("sell","gnr",pair.gnr,null,null),null);
  assert.equal(makerPair("buy","btc",null,10000,0),null);
  assert.equal(makerPair("buy","gnr",1,null,1),null);
  assert.equal(makerPair("sell","gnr",1,null,1).sats,1);
});

test("rounding does not worsen the user's limit even above JS multiplication precision",()=>{
  for(const side of ["buy","sell"])for(const anchor of ["gnr","btc"]){
    for(const price of [9133,300123456,1000000001,410005123456]){
      for(const n of [12345,100000001,5123456789,2100000000000000]){
        const q=makerPair(side,anchor,n,n,price);
        if(!q)continue;
        assert.equal(anchor==="gnr"?q.gnr:q.sats,n);
        const diff=BigInt(q.sats)*100000000000000n-BigInt(q.gnr)*BigInt(price);
        assert.ok(side==="buy"?diff<=0n:diff>=0n);
        assert.ok((diff<0n?-diff:diff)<(anchor==="gnr"?100000000000000n:BigInt(price)));
      }
    }
  }
});
test("BTC caps buying, GNR caps selling and unknown funds cannot drive Max",()=>{
  const q={gnr:10000000000,sats:30000};
  assert.equal(makerAllowed(q,"buy",makerCap(32200,2200)),true);
  assert.equal(makerAllowed(q,"buy",makerCap(32199,2200)),false);
  assert.equal(makerAllowed(q,"sell",makerCap(10000010240,10240)),true);
  assert.equal(makerAllowed(q,"sell",makerCap(10000010239,10240)),false);
  assert.equal(makerCap(10000010243,10240,25),2500000000);
  for(const n of [null,0,NaN,-1,1.2,Number.MAX_SAFE_INTEGER+1])assert.equal(makerCap(n,0),0);
  for(const n of [null,-1,1.1,50001])assert.equal(makerCap(50000,n),0);
  assert.equal(makerCap(999,0,101),0);
});

test("matches native publish limits and serializes base units without exponents",()=>{
  for(const pair of [{gnr:5121,sats:10000},{gnr:2100000000000000,sats:100000000000}])
    assert.ok(makerAllowed(pair,"sell"));
  for(const pair of [{gnr:5120,sats:10000},{gnr:5121,sats:9999},{gnr:2100000000000001,sats:10000},{gnr:5121,sats:100000000001}])
    assert.ok(!makerAllowed(pair,"buy"));
  for(const n of [1,10,5121,10000000000,2100000000000000,Number.MAX_SAFE_INTEGER]){
    assert.equal(decimal(amountString(n),8),n);
  }
  assert.equal(amountString(1),"0.00000001");
  assert.equal(amountString(123000001,6),"123.000001");
  assert.equal(decimal("1e4",8),null);
  assert.equal(decimal("1.000000001",8),null);
  assert.equal(decimal("100,01",8),10001000000);
});

test("best price uses the original ratio even if the price display repeats",()=>{
  for(const side of ["buy","sell"])for(const sats of [10000,10001,12946583]){
    const level={gnr:30000000000,sats};
    assert.deepEqual(makerPair(side,"gnr",level.gnr,null,level),level);
    assert.deepEqual(makerPair(side,"btc",null,level.sats,level),level);
    assert.equal(makerPair(side,"gnr",level.gnr/2,null,level).sats,
      side==="buy"?Math.floor(sats/2):Math.ceil(sats/2));
  }
  assert.equal(makerPair("buy","gnr",10000,null,{gnr:0,sats:123}),null);
});
