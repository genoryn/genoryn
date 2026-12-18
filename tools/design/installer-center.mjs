/* Device detection runs before paint. Offline checks for both routes and the
   fixed official artifact links. Run with node --test tools/design/installer-center.mjs. */
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { runInNewContext } from "node:vm";

const read = file => readFileSync(new URL("../../website/" + file, import.meta.url), "utf8");
const script = read("assets/apps.js");
const installer = read("_app_installers.html");

function firstPaint(platform, userAgent, maxTouchPoints = 0, hash = "", hint = "") {
  const dataset = {};
  runInNewContext(script, {
    document: { documentElement: { dataset }, addEventListener() {} },
    navigator: { platform, userAgent, maxTouchPoints, userAgentData: { platform: hint } },
    location: { hash },
  });
  return [dataset.device, dataset.installer];
}

test("device suggestions respect mobile UAs, ChromeOS and iPad desktop mode", () => {
  for (const [platform, userAgent, touches, expected] of [
    ["Win32", "Windows NT 10.0", 0, "windows"],
    ["MacIntel", "Mac OS X", 0, "macos"],
    ["MacIntel", "Mac OS X", 5, "ios"],
    ["iPhone", "iPhone; CPU iPhone OS 17_2", 5, "ios"],
    ["Linux armv8l", "Linux; Android 14; Mobile", 5, "android"],
    ["Linux x86_64", "CrOS x86_64", 0, "extension"],
    ["Linux x86_64", "Linux", 0, "linux"],
  ]) assert.deepEqual(firstPaint(platform, userAgent, touches), [expected, expected]);
  assert.deepEqual(firstPaint("Linux", "Mobile", 5, "", "Android"), ["android", "android"]);
});

test("a fixed deep link wins without loading untrusted URLs from the hash", () => {
  assert.deepEqual(firstPaint("Win32", "Windows", 0, "#android"), ["windows", "android"]);
  assert.deepEqual(firstPaint("iPhone", "iPhone", 5, "#extension"), ["ios", "extension"]);
  for (const hash of ["#verify", "#https://invalid.example/x.apk", "#__proto__", "#node"]) {
    assert.deepEqual(firstPaint("MacIntel", "Mac", 0, hash), ["macos", "macos"]);
  }
});

test("both pages use the same signed artifact names and preserve independent Mac versioning", () => {
  for (const page of ["apps", "download"]) {
    const html = read(page + ".html");
    assert.ok(html.includes("<!--APP_INSTALLERS-->"));
    assert.ok(html.indexOf("/assets/apps.js") < html.indexOf("</head>"));
    assert.ok(html.includes("/assets/apps.css"));
  }
  for (const name of ["windows", "macos", "linux", "android", "extension", "ios"]) {
    assert.ok(installer.includes('data-choose="' + name + '"'));
    assert.ok(installer.includes('data-app="' + name + '"'));
  }
  for (const key of ["win-setup", "win-zip", "deb", "tgz", "android", "ext", "mac-dmg", "mac-zip"]) {
    assert.equal(installer.split("<!--SUM:" + key + "-->").length, 2);
  }
  const links = [...installer.matchAll(/href="([^"]+\.(?:exe|zip|dmg|apk|deb|tar\.gz))"/g)].map(m => m[1]);
  assert.equal(links.length, 9);
  assert.ok(links.includes("https://github.com/genoryn/genoryn/releases/latest/download/genoryn-krypton-android.apk"));
  for (const link of links) {
    if (link.includes("macOS-Universal")) {
      assert.ok(link.startsWith("<!--MAC_RELEASE-->GenorynKrypton-<!--MAC_VERSION-->-"));
    } else {
      assert.ok(link.startsWith("https://github.com/genoryn/genoryn/releases/"));
      assert.ok(link.includes("latest/download/") || link.includes("download/v<!--VERSION-->/"));
    }
  }
});
