/* SkySight overlay: injected into previewed HTML pages. Talks to the workbench by postMessage. */
(function () {
  if (window.__sky || window.parent === window) return;
  window.__sky = 1;
  var MODE = false, PINS = [], SELECTED = null;
  function post(m) { m.sky = 1; try { window.parent.postMessage(m, '*'); } catch (e) {} }
  function d() { return document; }
  var style = document.createElement('style');
  style.textContent = '.__sky{box-sizing:border-box}#__sky_hl{position:absolute;pointer-events:none;border:2px solid #6aa5ff;background:rgba(106,165,255,.14);z-index:2147483646;display:none}' +
    '.__sky_pin{position:absolute;z-index:2147483645;min-width:20px;height:20px;border-radius:99px;background:#e8a63a;color:#111;font:600 11px/20px system-ui,sans-serif;text-align:center;padding:0 5px;cursor:pointer;box-shadow:0 1px 5px rgba(0,0,0,.5)}' +
    '.__sky_pin.orphan{background:#888;outline:2px dashed #fff}.__sky_pin.sel{background:#6aa5ff;transform:scale(1.2)}.__sky_flash{outline:3px solid #6aa5ff!important;outline-offset:2px}' +
    '.__sky_rb{position:absolute;pointer-events:none;border:2px dashed #6aa5ff;background:rgba(106,165,255,.16);z-index:2147483646}' +
    '.__sky_region{position:absolute;pointer-events:none;border:2px dashed #e8a63a;background:rgba(232,166,58,.08);z-index:2147483644}.__sky_region.sel{border-color:#6aa5ff;background:rgba(106,165,255,.1)}' +
    'html.__sky_mode, html.__sky_mode *{cursor:crosshair!important;user-select:none!important}';
  function ready() {
    (document.head || document.documentElement).appendChild(style);
    var hl = document.createElement('div'); hl.id = '__sky_hl'; hl.className = '__sky';
    document.body.appendChild(hl);

    function cssPath(e) {
      var parts = [];
      while (e && e.nodeType === 1 && e.tagName !== 'HTML') {
        var p = e.tagName.toLowerCase();
        if (e.id && /^[A-Za-z][\w-]*$/.test(e.id)) { parts.unshift(p + '#' + e.id); break; }
        var sib = Array.prototype.filter.call(e.parentNode ? e.parentNode.children : [], function (c) { return c.tagName === e.tagName; });
        if (sib.length > 1) p += ':nth-of-type(' + (sib.indexOf(e) + 1) + ')';
        parts.unshift(p); e = e.parentElement;
      }
      return parts.join(' > ');
    }
    function cleanHtml(e) {
      var c = e.cloneNode(true);
      Array.prototype.forEach.call(c.querySelectorAll('.__sky, script[src*="__sky"]'), function (n) { n.remove(); });
      return c.outerHTML.replace(/\s+/g, ' ');
    }
    // the box a person sees for an element: tight around its text when it has direct text, else its own rect
    function tightRect(e) {
      var hasText = Array.prototype.some.call(e.childNodes, function (n) { return n.nodeType === 3 && n.textContent.trim(); });
      if (hasText) { var rg = document.createRange(); rg.selectNodeContents(e); var b = rg.getBoundingClientRect(); if (b.width && b.height) return b; }
      return e.getBoundingClientRect();
    }
    function info(e) {
      var r = e.getBoundingClientRect();
      return {
        selector: cssPath(e), tag: e.tagName.toLowerCase(),
        text: (e.innerText || e.alt || e.value || '').replace(/\s+/g, ' ').trim().slice(0, 120),
        html: cleanHtml(e).slice(0, 400),
        rect: { x: Math.round(r.left + window.scrollX), y: Math.round(r.top + window.scrollY), w: Math.round(r.width), h: Math.round(r.height) }
      };
    }
    function isOurs(t) { return t && t.closest && t.closest('.__sky'); }
    // ---- click = one element; click and drag = a region (a selection box over a larger section)
    var drag = null, rb = null, suppress = false;
    function pagePt(ev) { return { x: ev.clientX + window.scrollX, y: ev.clientY + window.scrollY }; }
    function placeBox(b, a, c) {
      b.style.left = Math.min(a.x, c.x) + 'px'; b.style.top = Math.min(a.y, c.y) + 'px';
      b.style.width = Math.abs(c.x - a.x) + 'px'; b.style.height = Math.abs(c.y - a.y) + 'px';
    }
    function clearBox() { if (rb) { rb.remove(); rb = null; } }
    function lca(list) {
      var chain = []; for (var n = list[0]; n; n = n.parentElement) chain.push(n);
      for (var i = 1; i < list.length; i++) { while (chain.length && !chain[0].contains(list[i])) chain.shift(); }
      return chain[0] || document.body;
    }
    function regionInfo(a, c, ev) {
      var x0 = Math.min(a.x, c.x), y0 = Math.min(a.y, c.y), w = Math.abs(c.x - a.x), h = Math.abs(c.y - a.y);
      var inside = [], all = document.body.querySelectorAll('*'), sx = window.scrollX, sy = window.scrollY;
      for (var i = 0; i < all.length && i < 5000; i++) {
        var e = all[i]; if (e.closest('.__sky') || /^(SCRIPT|STYLE|LINK|META|HEAD|TITLE|BR)$/.test(e.tagName)) continue;
        var r = tightRect(e); if (r.width < 1 || r.height < 1) continue;
        var cx = r.left + sx + r.width / 2, cy = r.top + sy + r.height / 2;
        if (cx >= x0 && cx <= x0 + w && cy >= y0 && cy <= y0 + h && r.width * r.height <= w * h * 1.2) inside.push(e);
      }
      var anc = inside.length ? lca(inside) : (document.elementFromPoint(Math.min(window.innerWidth - 1, Math.max(0, x0 + w / 2 - sx)), Math.min(window.innerHeight - 1, Math.max(0, y0 + h / 2 - sy))) || document.body);
      var leaves = inside.filter(function (e) { return !Array.prototype.some.call(e.children, function (k) { return inside.indexOf(k) >= 0; }); }).slice(0, 6);
      var ar = anc.getBoundingClientRect(), base = info(anc);
      base.rect = { x: Math.round(x0), y: Math.round(y0), w: Math.round(w), h: Math.round(h) };
      return {
        info: base,
        region: { x: Math.round(x0), y: Math.round(y0), w: Math.round(w), h: Math.round(h), dx: Math.round(x0 - (ar.left + sx)), dy: Math.round(y0 - (ar.top + sy)) },
        contains: leaves.map(function (e) { return { selector: cssPath(e), tag: e.tagName.toLowerCase(), text: (e.innerText || e.alt || e.value || '').replace(/\s+/g, ' ').trim().slice(0, 80) }; })
      };
    }
    document.addEventListener('mousedown', function (ev) {
      if (!MODE) return;
      ev.preventDefault(); ev.stopPropagation();
      if (ev.button !== 0 || isOurs(ev.target)) return;
      drag = { sx: ev.clientX, sy: ev.clientY, p0: pagePt(ev), on: false };
    }, true);
    document.addEventListener('mousemove', function (ev) {
      if (!MODE) return;
      if (drag) {
        if (!drag.on && Math.hypot(ev.clientX - drag.sx, ev.clientY - drag.sy) > 6) {
          drag.on = true; hl.style.display = 'none'; clearBox();
          rb = document.createElement('div'); rb.className = '__sky __sky_rb'; document.body.appendChild(rb);
        }
        if (drag.on) { placeBox(rb, drag.p0, pagePt(ev)); ev.preventDefault(); return; }
      }
      var t = ev.target;
      if (!t || t === document.documentElement || isOurs(t)) { hl.style.display = 'none'; return; }
      var r = t.getBoundingClientRect();
      hl.style.display = 'block'; hl.style.left = (r.left + window.scrollX) + 'px'; hl.style.top = (r.top + window.scrollY) + 'px';
      hl.style.width = r.width + 'px'; hl.style.height = r.height + 'px';
    }, true);
    document.addEventListener('mouseup', function (ev) {
      if (!MODE) return;
      ev.preventDefault(); ev.stopPropagation();
      var d = drag; drag = null;
      if (d && d.on) {
        suppress = true; setTimeout(function () { suppress = false; }, 80);
        var r = regionInfo(d.p0, pagePt(ev), ev);
        if (r.region.w < 8 && r.region.h < 8) { clearBox(); return; }
        post({ t: 'pick', kind: 'dom', info: r.info, region: r.region, contains: r.contains, x: ev.clientX, y: ev.clientY });
      }
    }, true);
    document.addEventListener('click', function (ev) {
      if (!MODE) return; var t = ev.target;
      if (t && t.closest && t.closest('.__sky_pin')) return;
      ev.preventDefault(); ev.stopPropagation(); ev.stopImmediatePropagation();
      if (suppress) { suppress = false; return; }
      if (!t || isOurs(t)) return;
      post({ t: 'pick', kind: 'dom', info: info(t), x: ev.clientX, y: ev.clientY });
    }, true);
    document.addEventListener('submit', function (ev) { if (MODE) { ev.preventDefault(); ev.stopPropagation(); } }, true);
    document.addEventListener('keydown', function (ev) {
      var t = ev.target; if (t && (t.tagName === 'INPUT' || t.tagName === 'TEXTAREA' || t.isContentEditable)) return;
      post({ t: 'key', key: ev.key, ctrl: ev.ctrlKey || ev.metaKey });
    }, true);

    window.addEventListener('wheel', function (ev) {
      if (ev.ctrlKey || ev.metaKey) { ev.preventDefault(); post({ t: 'wheel', dy: ev.deltaY }); }
    }, { passive: false });

    function render() {
      Array.prototype.forEach.call(document.querySelectorAll('.__sky_pin, .__sky_region'), function (p) { p.remove(); });
      PINS.forEach(function (c) {
        var el = null; try { el = c.selector ? document.querySelector(c.selector) : null; } catch (e) {}
        var pin = document.createElement('div'); pin.className = '__sky __sky_pin' + (el ? '' : ' orphan') + (SELECTED === c.id ? ' sel' : ''); pin.textContent = c.id; pin.title = c.comment || '';
        var x, y;
        if (c.region) {
          var rg = c.region, ox = rg.x, oy = rg.y;
          if (el && rg.dx != null) { var er = el.getBoundingClientRect(); ox = er.left + window.scrollX + rg.dx; oy = er.top + window.scrollY + rg.dy; }
          var box = document.createElement('div'); box.className = '__sky __sky_region' + (SELECTED === c.id ? ' sel' : '');
          box.style.left = ox + 'px'; box.style.top = oy + 'px'; box.style.width = rg.w + 'px'; box.style.height = rg.h + 'px';
          document.body.appendChild(box);
          x = ox - 6; y = oy - 10;
        } else if (el) { var r = el.getBoundingClientRect(); x = r.right + window.scrollX - 12; y = r.top + window.scrollY - 10; }
        else { x = (c.rect && c.rect.x) || 0; y = (c.rect && c.rect.y) || 0; }
        pin.style.left = Math.max(0, x) + 'px'; pin.style.top = Math.max(0, y) + 'px';
        pin.onclick = function (e) { e.stopPropagation(); e.preventDefault(); post({ t: 'pin', id: c.id }); };
        document.body.appendChild(pin);
      });
    }
    window.addEventListener('message', function (e) {
      var m = e.data; if (!m || !m.sky || e.source !== window.parent) return;
      if (m.t === 'mode') { MODE = !!m.on; document.documentElement.classList.toggle('__sky_mode', MODE); if (!MODE) { hl.style.display = 'none'; drag = null; clearBox(); } }
      else if (m.t === 'pins') { PINS = m.pins || []; SELECTED = m.selected; clearBox(); render(); }
      else if (m.t === 'clearbox') { clearBox(); }
      else if (m.t === 'flash') {
        var el = null; try { el = document.querySelector(m.selector); } catch (x) {}
        if (el) { el.scrollIntoView({ block: 'center', behavior: 'smooth' }); el.classList.add('__sky_flash'); setTimeout(function () { el.classList.remove('__sky_flash'); }, 1400); }
      } else if (m.t === 'scroll') { window.scrollTo(m.x || 0, m.y || 0); }
      else if (m.t === 'measure') { post({ t: 'size', w: document.documentElement.scrollWidth, h: document.documentElement.scrollHeight }); }
    });
    setInterval(function () { if (PINS.length) render(); }, 1500);
    window.addEventListener('resize', function () { if (PINS.length) render(); });
    ['pushState', 'replaceState'].forEach(function (k) {
      var o = history[k]; history[k] = function () { var r = o.apply(this, arguments); post({ t: 'nav', url: location.pathname + location.search + location.hash }); return r; };
    });
    window.addEventListener('popstate', function () { post({ t: 'nav', url: location.pathname + location.search + location.hash }); });
    window.addEventListener('hashchange', function () { post({ t: 'nav', url: location.pathname + location.search + location.hash }); });
    window.addEventListener('scroll', function () { post({ t: 'scroll', x: window.scrollX, y: window.scrollY }); }, { passive: true });
    post({ t: 'ready', kind: 'dom', url: location.pathname + location.search + location.hash, title: document.title });
  }
  if (document.body) ready(); else document.addEventListener('DOMContentLoaded', ready);
})();
