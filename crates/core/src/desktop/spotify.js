// Follows Paper and Ink while Spotify runs: papershell rewrites colors.css, and this
// looks whether it has.
(function papershell() {
  const sheet = document.createElement("style");
  const seen = new WeakSet();
  let last = "";

  async function colors() {
    const text = await (await fetch("/colors.css", { cache: "no-store" })).text();
    if (text === last || !text.includes("--spice-main")) return;
    last = text;
    sheet.textContent = text;
    document.body.append(sheet);
    const dark = /--spice-dark:\s*#ffffff/i.test(text);
    document.documentElement.style.colorScheme = dark ? "dark" : "light";
  }

  // Spotify fades pictures into its own black, whatever the theme. Its sheets come as
  // they are needed, so they are gone through as they come.
  function fades() {
    for (const s of document.styleSheets) {
      if (s.ownerNode === sheet || seen.has(s)) continue;
      let rules;
      try {
        rules = s.cssRules;
      } catch (e) {
        continue;
      }
      if (!rules.length) continue;
      seen.add(s);
      walk(rules);
    }
  }

  function walk(rules) {
    for (const r of rules) {
      if (r.cssRules && r.cssRules.length) walk(r.cssRules);
      const image = r.style && r.style.backgroundImage;
      if (!image || !/oklch\(0?\.18 0 0|rgba?\(18, 18, 18/.test(image)) continue;
      r.style.backgroundImage = image
        .replace(/oklch\(0?\.18 0 0(?: \/ ([\d.]+%?))?\)/g, (_, a) => `rgba(var(--spice-rgb-main), ${a || 1})`)
        .replace(/rgba\(18, 18, 18, ([\d.]+)\)/g, "rgba(var(--spice-rgb-main), $1)")
        .replace(/rgb\(18, 18, 18\)/g, "var(--spice-main)");
    }
  }

  async function look() {
    try {
      fades();
      await colors();
    } catch (e) {
      // colors.css isn't there for a moment, while it is being written.
    }
    setTimeout(look, 1000);
  }

  look();
})();
