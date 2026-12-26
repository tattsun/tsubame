// Plays the recording at the end of index.html in the window at its top:
// what tsubame showed, when it showed it (docs/site.md). Reads nothing but
// the page, keeps nothing and sends nothing. Without it the window shows
// the recording's last picture.
(function () {
  'use strict';
  var box = document.getElementById('window'), live = box.querySelector('.live');
  var button = box.querySelector('button'), label = button.querySelector('span'), icon = button.querySelector('use');
  var recording = JSON.parse(document.getElementById('recording').textContent), frames = recording.frames;
  var LEAD = 600; // milliseconds before the first key
  var at = -1, time = 0, before = 0, playing = false;

  function make(name, text) {
    var e = document.createElement('span');
    e.className = name;
    if (text) e.textContent = text;
    return e;
  }
  function mark(name, symbol) {
    var ns = 'http://www.w3.org/2000/svg', svg = document.createElementNS(ns, 'svg');
    svg.setAttribute('class', name);
    svg.appendChild(document.createElementNS(ns, 'use')).setAttribute('href', '#' + symbol);
    return svg;
  }
  // The candidate window, or the suggestions, which have no numbers.
  function list(l) {
    var candidates = 'position' in l;
    var window = make('list' + (candidates && l.model !== null ? ' starred' : ''));
    l.items.forEach(function (text, i) {
      var row = window.appendChild(make('row' + (candidates && l.selected === i ? ' sel' : '')));
      if (candidates) row.appendChild(make('no', String(i + 1)));
      row.appendChild(make('t', text));
      if (candidates && l.labels && l.labels[i]) row.appendChild(make('lb', l.labels[i]));
      if (candidates && l.model === i) row.appendChild(mark('star', 'star'));
    });
    if (candidates) {
      var foot = window.appendChild(make('foot'));
      foot.appendChild(mark('pg' + (l.before ? '' : ' off'), 'before'));
      foot.appendChild(mark('pg' + (l.after ? '' : ' off'), 'after'));
      foot.appendChild(make('pos', l.position));
    }
    return window;
  }
  // As the text service does: under the text, and as far to the left as it
  // must be to stay on the screen, which is the window here, or the part of
  // it that a section shows.
  function place(lists) {
    lists.forEach(function (window) {
      var edge = window.closest('.win, .names > div, .part').getBoundingClientRect().right;
      // The phrase's first line; WebKit also counts an empty one before it.
      var lines = Array.from(window.parentNode.getClientRects()).filter(function (r) { return r.width; });
      var over = (lines[0] ? lines[0].left : 0) + window.offsetWidth - edge + 8;
      window.style.setProperty('--x', Math.min(0, -over) + 'px');
    });
  }
  function placeAll() { place(document.querySelectorAll('.list')); }
  function show(frame) {
    var phrases = frame && frame[2] ? frame[2].split('|') : [], focus = 0;
    live.textContent = '';
    if (frame && frame[1]) live.appendChild(make('done', recording.text.slice(0, frame[1])));
    phrases.forEach(function (p, i) { if (/^f/i.test(p)) focus = i; });
    phrases.forEach(function (p, i) {
      var style = p[0].toLowerCase(), e = live.appendChild(make(style + (style === p[0] ? '' : ' m'), p.slice(1)));
      if (i === focus && frame[3] >= 0) e.appendChild(list(recording.lists[frame[3]]));
    });
    live.appendChild(make('caret'));
    place(live.querySelectorAll('.list'));
  }

  function offer(symbol, text, name) {
    icon.setAttribute('href', '#' + symbol);
    label.textContent = text;
    button.setAttribute('aria-label', name);
  }
  function end() {
    playing = false;
    show(frames[at = frames.length - 1]);
    offer('again', 'もう一度', 'もう一度再生');
  }
  function step(now) {
    if (!playing) return;
    time += Math.min(now - before, 100); // a hidden page does not play on
    before = now;
    var next = at;
    while (next + 1 < frames.length && frames[next + 1][0] + LEAD <= time) next++;
    if (next !== at) show(frames[at = next]);
    if (at + 1 < frames.length) requestAnimationFrame(step);
    else end();
  }
  function play() {
    at = -1;
    time = 0;
    before = performance.now();
    playing = true;
    show(null);
    offer('stop', '停止', '再生を停止');
    requestAnimationFrame(step);
  }

  // Now, and whenever the page's width or its fonts change.
  if (window.ResizeObserver) new ResizeObserver(placeAll).observe(document.querySelector('.frame'));
  button.hidden = false;
  button.addEventListener('click', function () { if (playing) end(); else play(); });
  addEventListener('beforeprint', end);
  if (!window.IntersectionObserver || matchMedia('(prefers-reduced-motion: reduce)').matches) {
    // The last picture stays, and moves only when asked to.
    offer('start', '再生', '再生');
    return;
  }
  show(null);
  new IntersectionObserver(function (seen, watch) {
    if (seen.some(function (s) { return s.isIntersecting; })) {
      watch.disconnect();
      if (at < 0 && !playing) play();
    }
  }, { threshold: 0.4 }).observe(box);
})();
