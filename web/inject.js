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
    'html.__sky_mode, html.__sky_mode *{cursor:crosshair!important}';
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
    function info(e) {
      var r = e.getBoundingClientRect();
      return {
        selector: cssPath(e), tag: e.tagName.toLowerCase(),
        text: (e.innerText || e.alt || e.value || '').replace(/\s+/g, ' ').trim().slice(0, 120),
        html: e.outerHTML.replace(/\s+/g, ' ').slice(0, 400),
        rect: { x: Math.round(r.left + window.scrollX), y: Math.round(r.top + window.scrollY), w: Math.round(r.width), h: Math.round(r.height) }
      };
    }
    function isOurs(t) { return t && t.closest && t.closest('.__sky'); }
    document.addEventListener('mousemove', function (ev) {
      if (!MODE) return; var t = ev.target;
      if (!t || t === document.documentElement || t === document.body && false || isOurs(t)) { hl.style.display = 'none'; return; }
      var r = t.getBoundingClientRect();
      hl.style.display = 'block'; hl.style.left = (r.left + window.scrollX) + 'px'; hl.style.top = (r.top + window.scrollY) + 'px';
      hl.style.width = r.width + 'px'; hl.style.height = r.height + 'px';
    }, true);
    document.addEventListener('click', function (ev) {
      if (!MODE) return; var t = ev.target;
      if (t && t.closest && t.closest('.__sky_pin')) return;
      ev.preventDefault(); ev.stopPropagation(); ev.stopImmediatePropagation();
      if (!t || isOurs(t)) return;
      post({ t: 'pick', kind: 'dom', info: info(t), x: ev.clientX, y: ev.clientY });
    }, true);
    ['submit', 'mousedown', 'mouseup'].forEach(function (n) { document.addEventListener(n, function (ev) { if (MODE) { ev.preventDefault(); ev.stopPropagation(); } }, true); });
    document.addEventListener('keydown', function (ev) {
      var t = ev.target; if (t && (t.tagName === 'INPUT' || t.tagName === 'TEXTAREA' || t.isContentEditable)) return;
      post({ t: 'key', key: ev.key, ctrl: ev.ctrlKey || ev.metaKey });
    }, true);

    window.addEventListener('wheel', function (ev) {
      if (ev.ctrlKey || ev.metaKey) { ev.preventDefault(); post({ t: 'wheel', dy: ev.deltaY }); }
    }, { passive: false });

    function render() {
      Array.prototype.forEach.call(document.querySelectorAll('.__sky_pin'), function (p) { p.remove(); });
      PINS.forEach(function (c) {
        var el = null; try { el = c.selector ? document.querySelector(c.selector) : null; } catch (e) {}
        var pin = document.createElement('div'); pin.className = '__sky __sky_pin' + (el ? '' : ' orphan') + (SELECTED === c.id ? ' sel' : ''); pin.textContent = c.id; pin.title = c.comment || '';
        var x, y;
        if (el) { var r = el.getBoundingClientRect(); x = r.right + window.scrollX - 12; y = r.top + window.scrollY - 10; }
        else { x = (c.rect && c.rect.x) || 0; y = (c.rect && c.rect.y) || 0; }
        pin.style.left = Math.max(0, x) + 'px'; pin.style.top = Math.max(0, y) + 'px';
        pin.onclick = function (e) { e.stopPropagation(); e.preventDefault(); post({ t: 'pin', id: c.id }); };
        document.body.appendChild(pin);
      });
    }
    window.addEventListener('message', function (e) {
      var m = e.data; if (!m || !m.sky || e.source !== window.parent) return;
      if (m.t === 'mode') { MODE = !!m.on; document.documentElement.classList.toggle('__sky_mode', MODE); if (!MODE) hl.style.display = 'none'; }
      else if (m.t === 'pins') { PINS = m.pins || []; SELECTED = m.selected; render(); }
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
