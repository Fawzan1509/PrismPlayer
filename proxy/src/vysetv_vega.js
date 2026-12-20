// Vega Multi-File Provider Adapter for PrismPlayer / VyseTV
// Executes composed dist/<value>/{posts,meta,stream,episodes,catalog}.js modules.
(function (g) {
  var V = { base: '', value: '', mods: {}, loaded: {}, urls: null, kv: {}, glob: {} };
  var _vegaDeadline = Date.now() + 18000;
  function _left() { return _vegaDeadline - Date.now(); }

  var commonHeaders = {
    'sec-ch-ua': '"Not_A Brand";v="8", "Chromium";v="120", "Google Chrome";v="120"',
    'sec-ch-ua-mobile': '?1',
    'sec-ch-ua-platform': '"Android"',
    'User-Agent': 'Mozilla/5.0 (Linux; Android 10; K) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Mobile Safari/537.36',
    'Accept-Language': 'en-US,en;q=0.9'
  };

  async function getBaseUrl(key) {
    if (V.urls == null) {
      V.urls = {};
      if (V.base) {
        try {
          var r = await http(V.base + '/urls.json', { timeout: 4000 });
          if (r && r.text) V.urls = JSON.parse(r.text) || {};
        } catch (e) {}
      }
    }
    var target = String(key || '').toLowerCase();
    var e = V.urls[key] || V.urls[target];
    if (!e) {
      var foundKey = Object.keys(V.urls).filter(function (x) { return x.toLowerCase() === target; })[0];
      e = foundKey && V.urls[foundKey];
    }
    return e && e.url ? String(e.url).replace(/\/+$/, '') : '';
  }

  var kvStore = {
    get: async function (k) { return V.kv[k]; },
    set: async function (k, v) { V.kv[k] = v; },
    delete: async function (k) { var h = k in V.kv; delete V.kv[k]; return h; },
    keys: async function () { return Object.keys(V.kv); },
    clear: async function () { V.kv = {}; }
  };

  var ctx = {
    axios: typeof require === 'function' ? require('axios') : __axiosMod,
    cheerio: typeof require === 'function' ? require('cheerio') : __cheerioMod,
    Crypto: g.crypto || {},
    crypto: g.crypto || {},
    commonHeaders: commonHeaders,
    getBaseUrl: getBaseUrl,
    kvStore: kvStore,
    openWebView: async function () {
      throw new Error('This Vega provider requires a browser WebView challenge, which cannot run headless.');
    },
    getCookies: async function () { return {}; }
  };

  function __awaiter(thisArg, _arguments, P, generator) {
    P = P || Promise;
    return new P(function (resolve, reject) {
      function fulfilled(value) { try { step(generator.next(value)); } catch (e) { reject(e); } }
      function rejected(value) { try { step(generator['throw'](value)); } catch (e) { reject(e); } }
      function step(result) {
        result.done ? resolve(result.value) : new P(function (res) { res(result.value); }).then(fulfilled, rejected);
      }
      step((generator = generator.apply(thisArg, _arguments || [])).next());
    });
  }

  function load(name) {
    if (V.loaded[name]) return V.loaded[name].exports;
    var fn = V.mods[name];
    if (!fn) return null;
    var m = { exports: {} };
    V.loaded[name] = m;
    fn(m.exports, m, typeof require === 'function' ? require : function () { return {}; }, __awaiter, V.glob);
    return m.exports;
  }

  g.__vega = {
    source: function (base, value) { V.base = String(base || '').replace(/\/+$/, ''); V.value = String(value || ''); },
    module: function (name, fn) { V.mods[name] = fn; },
    load: load,
    ctx: ctx,
    V: V
  };

  function __vegaTitle(p) {
    var t = String((p && p.title) || '').replace(/^\s*(?:download|watch|stream)\s+/i, '');
    return t.replace(/\s+(?:full\s+)?(?:movie|series|web\s*series)\b.*$/i, function (m) {
      return /\(\d{4}\)|\b(19|20)\d{2}\b/.test(m) ? m : '';
    });
  }
  function __vegaQ(s) {
    var m = /(\d{3,4})\s*p\b/i.exec(String(s || '')) || /\b(2160|1080|720|480|360)\b/.exec(String(s || ''));
    return m ? +m[1] : (/\b4k\b/i.test(s || '') ? 2160 : 0);
  }
  function __vegaRank(n) { return n === 1080 ? 0 : n === 720 ? 1 : n === 2160 ? 2 : n === 480 ? 3 : n ? 4 : 5; }
  function __vegaNum(re, s) { var m = re.exec(String(s || '')); return m ? +m[1] : null; }

  function __vegaMovieLinks(info) {
    var out = [];
    (info.linkList || []).forEach(function (e) {
      (e.directLinks || []).forEach(function (d) {
        if (d && d.link) out.push({ link: d.link, quality: __vegaQ(e.quality) || __vegaQ(e.title) || __vegaQ(d.title), title: d.title || e.title });
      });
    });
    out.sort(function (a, b) { return __vegaRank(a.quality) - __vegaRank(b.quality); });
    return out.slice(0, 4);
  }

  async function __vegaEpisodeLinks(info, q, epMod) {
    var list = info.linkList || [];
    var seasonOf = function (e) { return __vegaNum(/\b(?:season|s)\s*0*(\d{1,2})\b/i, e && e.title); };
    var entries = list.filter(function (e) { return seasonOf(e) === q.season; });
    if (!entries.length && list.length === 1 && seasonOf(list[0]) == null) entries = list;
    if (!entries.length && q.season === 1 && list.every(function (e) { return seasonOf(e) == null; })) entries = list;
    entries.sort(function (a, b) { return __vegaRank(__vegaQ(a.quality) || __vegaQ(a.title)) - __vegaRank(__vegaQ(b.quality) || __vegaQ(b.title)); });
    var out = [];
    var n = Number(q.episode || 1);
    for (var i = 0; i < Math.min(entries.length, 3); i++) {
      var e = entries[i], eps = e.directLinks || [];
      if (!eps.length && e.episodesLink && epMod && epMod.getEpisodes) {
        try { eps = (await epMod.getEpisodes({ url: e.episodesLink, providerContext: ctx, signal: new AbortController().signal })) || []; }
        catch (err) { console.log('episodes ' + e.episodesLink + ': ' + String((err && err.message) || err)); eps = []; }
      }
      var hit = eps.filter(function (ep) {
        var t = (ep && ep.title) || '';
        return __vegaNum(/\b(?:episode|ep|e)\s*0*(\d{1,4})\b/i, t) === n ||
               __vegaNum(/^\s*0*(\d{1,4})\b/, t) === n;
      })[0] || (eps.length >= n && !eps.some(function (x) { return /\d/.test((x && x.title) || ''); }) ? eps[n - 1] : null);
      if (hit && hit.link) out.push({ link: hit.link, quality: __vegaQ(e.quality) || __vegaQ(e.title) || __vegaQ(hit.title), title: hit.title });
    }
    return out;
  }

  function __vegaType(t, link) {
    t = String(t || '').toLowerCase();
    if (/m3u8|hls/.test(t) || /\.m3u8(\?|$)/i.test(link)) return 'hls';
    if (/mpd|dash/.test(t) || /\.mpd(\?|$)/i.test(link)) return 'dash';
    return 'mp4';
  }

  function __vegaHeaders(h, page) {
    if (h && typeof h === 'object' && Object.keys(h).length) return h;
    var site = /^(https?:\/\/[^\/?#]+)/i.exec(String(page || ''));
    return site ? { Referer: site[1] + '/' } : undefined;
  }

  async function __vegaResolve(links, tv) {
    var streamMod = load('stream'), signal = new AbortController().signal;
    var got = await Promise.all(links.map(function (l) {
      return (async function () {
        try {
          var s = await streamMod.getStream({ link: l.link, type: tv ? 'series' : 'movie', signal: signal, providerContext: ctx, isDownload: false });
          return { l: l, s: Array.isArray(s) ? s : (s ? [s] : []) };
        } catch (e) {
          console.log('stream ' + l.link + ': ' + String((e && e.message) || e));
          return { l: l, s: [] };
        }
      })();
    }));
    var out = [], have = {};
    got.forEach(function (gItem) {
      gItem.s.forEach(function (s) {
        if (!s || !s.link || s.drm || !/^https?:/i.test(s.link) || have[s.link]) return;
        if (String(s.type || '').toLowerCase() === 'image' || /\.(?:jpe?g|png|webp|gif|avif)(?:[?#]|$)/i.test(s.link)) return;
        have[s.link] = true;
        var ql = s.quality ? (/^\d+$/.test(String(s.quality)) ? s.quality + 'p' : String(s.quality)) : (gItem.l.quality ? gItem.l.quality + 'p' : '');
        out.push({
          url: s.link,
          type: __vegaType(s.type, s.link),
          quality: ql,
          server: s.server || V.value,
          label: s.tag || s.title || undefined,
          headers: __vegaHeaders(s.headers, gItem.l.link),
          subtitles: Array.isArray(s.subtitles) ? s.subtitles : undefined
        });
      });
    });
    return out.slice(0, 12);
  }

  g.getStreams = async function (q) {
    var posts = load('posts'), metaMod = load('meta'), streamMod = load('stream'), epMod = load('episodes') || {};
    if (!metaMod || !metaMod.getMeta || !streamMod || !streamMod.getStream) {
      console.log('vega provider missing meta or stream module');
      return [];
    }
    if (!posts || (!posts.getSearchPosts && !posts.getPosts)) {
      console.log('vega provider missing posts search module');
      return [];
    }
    var signal = new AbortController().signal;
    var cands = [], qs = searchQueries(q), seen = {};
    for (var i = 0; i < qs.length && !cands.length && _left() > 2500; i++) {
      var items = [];
      try {
        items = await posts.getSearchPosts({ searchQuery: qs[i], page: 1, providerValue: V.value, signal: signal, providerContext: ctx });
      } catch (e) {
        console.log('search "' + qs[i] + '": ' + String((e && e.message) || e));
      }
      cands = rankMatches(Array.isArray(items) ? items : [], q, __vegaTitle).filter(function (p) {
        if (!p || !p.link || seen[p.link]) return false;
        return (seen[p.link] = true);
      });
    }
    if (!cands.length) {
      console.log('title not found on Vega provider "' + V.value + '"');
      return [];
    }
    for (var c = 0; c < Math.min(cands.length, 3) && _left() > 2500; c++) {
      var info;
      try { info = await metaMod.getMeta({ link: cands[c].link, provider: V.value, providerContext: ctx, signal: signal }); }
      catch (e) { console.log('meta ' + cands[c].link + ': ' + String((e && e.message) || e)); continue; }
      if (!info) continue;
      if (q.imdbId && info.imdbId && /^tt\d+$/.test(info.imdbId) && info.imdbId !== q.imdbId) {
        console.log('skipped mismatch IMDb id: ' + info.imdbId);
        continue;
      }
      var links = q.isTv ? await __vegaEpisodeLinks(info, q, epMod) : __vegaMovieLinks(info);
      if (!links.length) {
        console.log('no matching ' + (q.isTv ? 'episode' : 'movie') + ' links on ' + cands[c].link);
        continue;
      }
      var out = await __vegaResolve(links, q.isTv);
      if (out.length) return out;
    }
    return [];
  };
})(globalThis);
