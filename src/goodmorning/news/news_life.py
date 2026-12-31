"""Location-aware keyless local news sourcing for the Life category.

Resolves the user's saved city/region (reusing Open-Meteo geocoding metadata
with local caching and graceful raw-string fallback), selects live-verified
curated regional RSS feeds and Bing News RSS search queries, decodes redirect
wrapper URLs to clean direct publisher URLs, and enforces strict safety bounds
(public HTTPS feeds, bounded reads, safe XML parsing, no API keys).
"""

import hashlib
import ipaddress
import json
import os
import re
import tempfile
import time
import urllib.parse
import urllib.request
import xml.etree.ElementTree as ET
from pathlib import Path

from goodmorning import weather

from .news_cache import MAX_BYTES

GEOCODE_CACHE_TTL = 30 * 86400
_XML_UNSAFE_RE = re.compile(rb"<!(?:DOCTYPE|ENTITY)\b", re.IGNORECASE)
_BING_CLICK_HOSTS = frozenset({"bing.com", "www.bing.com", "cn.bing.com"})
_OPAQUE_WRAPPER_HOSTS = frozenset({"news.google.com"})
_FORECAST_WIDGET_DOMAINS = frozenset(
    {
        "weatherbug.com",
        "accuweather.com",
        "weather.com",
        "timeanddate.com",
        "foreca.com",
        "wunderground.com",
        "meteoprog.com",
    }
)
_FORECAST_SPAM_RE = re.compile(
    r"\b(?:\d+[- ]day|hourly|extended|weekly)\s+weather\s+forecast\b",
    re.IGNORECASE,
)
_TRACKING_PARAM_PREFIXES = ("utm_", "at_")
_TRACKING_PARAM_NAMES = frozenset({"fbclid", "gclid", "ocid", "ref"})

# Curated offline Pinyin -> Simplified Chinese fallback for major Chinese cities
# so mainland China queries still work cleanly if geocoding is offline or fails.
_CHINA_CITY_ZH = {
    "beijing": "北京",
    "shanghai": "上海",
    "guangzhou": "广州",
    "shenzhen": "深圳",
    "chengdu": "成都",
    "hangzhou": "杭州",
    "nanjing": "南京",
    "wuhan": "武汉",
    "xi'an": "西安",
    "xian": "西安",
    "chongqing": "重庆",
    "tianjin": "天津",
    "suzhou": "苏州",
    "changsha": "长沙",
    "qingdao": "青岛",
    "xiamen": "厦门",
    "dalian": "大连",
    "ningbo": "宁波",
    "hefei": "合肥",
    "fuzhou": "福州",
    "zhengzhou": "郑州",
    "jinan": "济南",
    "harbin": "哈尔滨",
    "shenyang": "沈阳",
    "kunming": "昆明",
    "wuxi": "无锡",
    "dongguan": "东莞",
    "foshan": "佛山",
    "zhuhai": "珠海",
    "nanchang": "南昌",
    "guiyang": "贵阳",
    "nanning": "南宁",
    "taiyuan": "太原",
    "shijiazhuang": "石家庄",
    "changchun": "长春",
    "lanzhou": "兰州",
    "urumqi": "乌鲁木齐",
    "haikou": "海口",
    "sanya": "三亚",
    "lhasa": "拉萨",
    "hohhot": "呼和浩特",
    "yinchuan": "银川",
    "xining": "西宁",
    "hong kong": "香港",
    "macau": "澳门",
}

# Unambiguous metro / transit / local aliases that belong to a city's resident life.
_CITY_ALIASES = {
    "london": (
        "london",
        "tfl",
        "london underground",
        "overground",
        "elizabeth line",
        "dlr",
        "heathrow",
        "gatwick",
    ),
    "manchester": ("manchester", "greater manchester", "metrolink", "salford"),
    "birmingham": ("birmingham", "west midlands"),
    "edinburgh": ("edinburgh", "lothian"),
    "glasgow": ("glasgow", "strathclyde"),
    "seattle": (
        "seattle",
        "king county",
        "puget sound",
        "sound transit",
        "sea-tac",
        "seatac",
        "wsdot",
        "sdot",
    ),
    "new york": (
        "new york",
        "nyc",
        "manhattan",
        "brooklyn",
        "queens",
        "bronx",
        "mta",
        "subway",
    ),
    "san francisco": ("san francisco", "bay area", "bart", "muni", "caltrain"),
    "los angeles": ("los angeles", "la metro", "socal", "lax"),
    "chicago": ("chicago", "cta", "metra", "cook county"),
    "boston": ("boston", "mbta", "greater boston"),
    "washington": ("washington", "d.c.", "wmata", "metro"),
    "toronto": ("toronto", "ttc", "gta", "go transit"),
    "vancouver": ("vancouver", "translink", "lower mainland", "metro vancouver"),
    "montreal": ("montreal", "montréal", "stm"),
    "melbourne": ("melbourne", "victoria", "ptv", "yarra trams"),
    "sydney": ("sydney", "nsw", "transport for nsw"),
    "tokyo": (
        "tokyo",
        "shibuya",
        "shinjuku",
        "yamanote",
        "haneda",
        "narita",
        "tokaido shinkansen",
    ),
    "shanghai": ("上海", "申城", "抵沪", "在沪", "返沪", "浦东", "虹桥"),
    "beijing": ("北京", "京城", "进京", "离京", "返京", "首都机场", "大兴机场"),
    "guangzhou": ("广州", "羊城", "穗", "白云机场"),
    "shenzhen": ("深圳", "鹏城", "宝安机场"),
    "chengdu": ("成都", "蓉城", "天府机场", "双流机场"),
    "hangzhou": ("杭州", "萧山机场"),
    "chongqing": ("重庆", "渝", "江北机场"),
    "wuhan": ("武汉", "天河机场"),
    "nanjing": ("南京", "禄口机场"),
    "tianjin": ("天津", "滨海机场"),
    "xi'an": ("西安", "咸阳机场"),
    "xian": ("西安", "咸阳机场"),
}

# Live-verified curated city/metro regional RSS feeds.
_CURATED_CITY_FEEDS = {
    ("GB", "london"): [
        {
            "name": "BBC London",
            "url": "https://feeds.bbci.co.uk/news/england/london/rss.xml",
            "lean": "center",
            "priority": 1,
        },
    ],
    ("GB", "manchester"): [
        {
            "name": "BBC Manchester",
            "url": "https://feeds.bbci.co.uk/news/england/manchester/rss.xml",
            "lean": "center",
            "priority": 1,
        },
    ],
    ("GB", "salford"): [
        {
            "name": "BBC Manchester",
            "url": "https://feeds.bbci.co.uk/news/england/manchester/rss.xml",
            "lean": "center",
            "priority": 1,
        },
    ],
    ("GB", "birmingham"): [
        {
            "name": "BBC Birmingham",
            "url": "https://feeds.bbci.co.uk/news/england/birmingham_and_black_country/rss.xml",
            "lean": "center",
            "priority": 1,
        },
    ],
    ("GB", "bristol"): [
        {
            "name": "BBC Bristol",
            "url": "https://feeds.bbci.co.uk/news/england/bristol/rss.xml",
            "lean": "center",
            "priority": 1,
        },
    ],
    ("GB", "bath"): [
        {
            "name": "BBC Bristol",
            "url": "https://feeds.bbci.co.uk/news/england/bristol/rss.xml",
            "lean": "center",
            "priority": 1,
        },
    ],
    ("GB", "leeds"): [
        {
            "name": "BBC Leeds",
            "url": "https://feeds.bbci.co.uk/news/england/leeds_and_west_yorkshire/rss.xml",
            "lean": "center",
            "priority": 1,
        },
    ],
    ("GB", "liverpool"): [
        {
            "name": "BBC Merseyside",
            "url": "https://feeds.bbci.co.uk/news/england/merseyside/rss.xml",
            "lean": "center",
            "priority": 1,
        },
    ],
    ("GB", "cambridge"): [
        {
            "name": "BBC Cambridgeshire",
            "url": "https://feeds.bbci.co.uk/news/england/cambridgeshire/rss.xml",
            "lean": "center",
            "priority": 1,
        },
    ],
    ("GB", "oxford"): [
        {
            "name": "BBC Oxford",
            "url": "https://feeds.bbci.co.uk/news/england/oxford/rss.xml",
            "lean": "center",
            "priority": 1,
        },
    ],
    ("GB", "edinburgh"): [
        {
            "name": "BBC Edinburgh",
            "url": "https://feeds.bbci.co.uk/news/scotland/edinburgh_east_and_fife/rss.xml",
            "lean": "center",
            "priority": 1,
        },
    ],
    ("GB", "glasgow"): [
        {
            "name": "BBC Glasgow",
            "url": "https://feeds.bbci.co.uk/news/scotland/glasgow_and_west/rss.xml",
            "lean": "center",
            "priority": 1,
        },
    ],
    ("CA", "toronto"): [
        {
            "name": "CBC Toronto",
            "url": "https://www.cbc.ca/webfeed/rss/rss-canada-toronto",
            "lean": "unrated",
            "priority": 1,
        },
    ],
    ("CA", "vancouver"): [
        {
            "name": "CBC BC",
            "url": "https://www.cbc.ca/webfeed/rss/rss-canada-britishcolumbia",
            "lean": "unrated",
            "priority": 1,
        },
    ],
    ("CA", "victoria"): [
        {
            "name": "CBC BC",
            "url": "https://www.cbc.ca/webfeed/rss/rss-canada-britishcolumbia",
            "lean": "unrated",
            "priority": 1,
        },
    ],
    ("CA", "montreal"): [
        {
            "name": "CBC Montreal",
            "url": "https://www.cbc.ca/webfeed/rss/rss-canada-montreal",
            "lean": "unrated",
            "priority": 1,
        },
    ],
    ("CA", "montréal"): [
        {
            "name": "CBC Montreal",
            "url": "https://www.cbc.ca/webfeed/rss/rss-canada-montreal",
            "lean": "unrated",
            "priority": 1,
        },
    ],
    ("CA", "calgary"): [
        {
            "name": "CBC Calgary",
            "url": "https://www.cbc.ca/webfeed/rss/rss-canada-calgary",
            "lean": "unrated",
            "priority": 1,
        },
    ],
    ("CA", "ottawa"): [
        {
            "name": "CBC Ottawa",
            "url": "https://www.cbc.ca/webfeed/rss/rss-canada-ottawa",
            "lean": "unrated",
            "priority": 1,
        },
    ],
    ("AU", "melbourne"): [
        {
            "name": "ABC Melbourne",
            "url": "https://www.abc.net.au/news/feed/54242/rss.xml",
            "lean": "unrated",
            "priority": 1,
        },
    ],
}

# Live-verified nation-level UK BBC feeds, used with city-relevance filtering
# when a UK city does not have a dedicated metro feed above.
_CURATED_UK_NATION_FEEDS = {
    "england": {
        "name": "BBC England",
        "url": "https://feeds.bbci.co.uk/news/england/rss.xml",
        "lean": "center",
        "priority": 1,
    },
    "scotland": {
        "name": "BBC Scotland",
        "url": "https://feeds.bbci.co.uk/news/scotland/rss.xml",
        "lean": "center",
        "priority": 1,
    },
    "wales": {
        "name": "BBC Wales",
        "url": "https://feeds.bbci.co.uk/news/wales/rss.xml",
        "lean": "center",
        "priority": 1,
    },
    "northern ireland": {
        "name": "BBC Northern Ireland",
        "url": "https://feeds.bbci.co.uk/news/northern_ireland/rss.xml",
        "lean": "center",
        "priority": 1,
    },
}

_BING_MARKETS = {
    "GB": "en-GB",
    "US": "en-US",
    "CA": "en-CA",
    "AU": "en-AU",
    "NZ": "en-NZ",
    "IE": "en-IE",
    "SG": "en-SG",
    "IN": "en-IN",
    "JP": "en-US",
}

_TRANSPORT_COUNTRIES = frozenset({"GB", "IE", "AU", "NZ", "SG"})
_CJK_RE = re.compile(r"[\u3400-\u9fff\uf900-\ufaff]")


def _is_public_url(url, *, require_https=False):
    if not isinstance(url, str):
        return False
    raw = url.strip()
    if not raw or len(raw) > 2000:
        return False
    try:
        parts = urllib.parse.urlsplit(raw)
    except ValueError:
        return False
    schemes = ("https",) if require_https else ("http", "https")
    if parts.scheme.lower() not in schemes:
        return False
    if parts.username or parts.password:
        return False
    host = (parts.hostname or "").strip().lower().rstrip(".")
    if (
        not host
        or host == "localhost"
        or host.endswith((".localhost", ".local", ".internal"))
    ):
        return False
    try:
        addr = ipaddress.ip_address(host)
    except ValueError:
        addr = None
    if addr is not None and not addr.is_global:
        return False
    return True


def _strip_tracking(url):
    parts = urllib.parse.urlsplit(url.strip())
    kept = []
    for part in parts.query.split("&"):
        if not part:
            continue
        key = part.split("=", 1)[0].lower()
        if key in _TRACKING_PARAM_NAMES or any(
            key.startswith(p) for p in _TRACKING_PARAM_PREFIXES
        ):
            continue
        kept.append(part)
    return urllib.parse.urlunsplit(
        (parts.scheme.lower(), parts.netloc.lower(), parts.path, "&".join(kept), "")
    )


def decode_redirect_url(url):
    """Unwrap Bing/redirect wrapper links into clean direct public publisher URLs.

    Returns empty string if the URL is unsafe or remains an opaque redirect wrapper.
    """
    if not _is_public_url(url):
        return ""
    parts = urllib.parse.urlsplit(url.strip())
    host = (parts.hostname or "").lower()
    if host in _OPAQUE_WRAPPER_HOSTS:
        return ""
    if host in _BING_CLICK_HOSTS and "apiclick" in parts.path.lower():
        qs = urllib.parse.parse_qs(parts.query)
        targets = qs.get("url") or qs.get("r") or []
        if not targets:
            return ""
        candidate = targets[0].strip()
        if not _is_public_url(candidate):
            return ""
        cand_host = (urllib.parse.urlsplit(candidate).hostname or "").lower()
        if cand_host in _BING_CLICK_HOSTS or cand_host in _OPAQUE_WRAPPER_HOSTS:
            return ""
        return _strip_tracking(candidate)
    return _strip_tracking(url)


def dedupe_url(url):
    """Normalized URL key for cross-section deduplication (strips tracking params)."""
    if not isinstance(url, str) or not url.strip():
        return ""
    try:
        cleaned = _strip_tracking(url)
        parts = urllib.parse.urlsplit(cleaned)
        path = parts.path.rstrip("/") or "/"
        host = parts.netloc.lower().removeprefix("www.")
        return urllib.parse.urlunsplit(
            (parts.scheme.lower(), host, path, parts.query, "")
        )
    except ValueError:
        return url.strip().lower()


def life_scope(city, region=""):
    """Stable city-scoped SQLite archive scope for Life news."""
    norm_city = " ".join((city or "").strip().casefold().split())
    norm_region = (region or "").strip().casefold() or "global"
    digest = hashlib.sha256(f"{norm_city}|{norm_region}".encode()).hexdigest()[:24]
    return f"life:{digest}"


def parse_city_string(city, region=""):
    """Best-effort parse of 'City, Admin1, CC' without network access."""
    raw = (city or "").strip()
    parts = [p.strip() for p in raw.split(",") if p.strip()]
    city_name = parts[0] if parts else raw
    country = ""
    admin1 = ""
    if len(parts) >= 2:
        last = parts[-1]
        if len(last) == 2 and last.isascii() and last.isalpha():
            country = "GB" if last.upper() == "UK" else last.upper()
            if len(parts) >= 3:
                admin1 = parts[1]
        else:
            admin1 = parts[1]
    norm_region = (region or "").strip().casefold()
    if norm_region not in ("mainland-china", "global"):
        norm_region = "mainland-china" if country == "CN" else "global"
    if not country and norm_region == "mainland-china":
        country = "CN"
    return {
        "raw": raw,
        "city": city_name,
        "admin1": admin1,
        "country": country,
        "region": norm_region,
    }


def _cache_file(cache_dir, key):
    if not cache_dir:
        return None
    digest = hashlib.sha256(key.encode("utf-8")).hexdigest()
    return Path(cache_dir) / "life_geocode" / f"{digest}.json"


def _read_geo_cache(path):
    if not path:
        return None
    try:
        if path.is_symlink() or not path.is_file():
            return None
        raw = path.read_bytes()
        if len(raw) > 16384:
            return None
        obj = json.loads(raw)
        if (
            isinstance(obj, dict)
            and obj.get("v") == 1
            and isinstance(obj.get("fetched_at"), (int, float))
            and 0 <= time.time() - obj["fetched_at"] < GEOCODE_CACHE_TTL
            and isinstance(obj.get("data"), dict)
        ):
            return obj["data"]
    except (OSError, ValueError):
        return None
    return None


def _write_geo_cache(path, data):
    if not path:
        return
    tmp = None
    try:
        path.parent.mkdir(parents=True, exist_ok=True)
        with tempfile.NamedTemporaryFile(
            mode="w", encoding="utf-8", dir=path.parent, delete=False
        ) as handle:
            tmp = handle.name
            json.dump(
                {"v": 1, "fetched_at": time.time(), "data": data},
                handle,
                ensure_ascii=False,
                separators=(",", ":"),
            )
        os.replace(tmp, path)
    except (OSError, ValueError):
        pass
    finally:
        if tmp and os.path.exists(tmp):
            try:
                os.unlink(tmp)
            except OSError:
                pass


def _lookup_china_zh_name(city_name, timeout=8):
    """Resolve an ASCII Chinese city name to Simplified Chinese via Open-Meteo."""
    q = urllib.parse.urlencode(
        {"name": city_name, "count": 5, "language": "zh", "format": "json"}
    )
    data = weather.http_get_json(
        "https://geocoding-api.open-meteo.com/v1/search?" + q, timeout=timeout
    )
    for item in data.get("results") or []:
        if not isinstance(item, dict):
            continue
        if str(item.get("country_code", "")).upper() != "CN":
            continue
        name = str(item.get("name") or "").strip()
        if name and _CJK_RE.search(name):
            return name.removesuffix("市") if len(name) > 2 else name
    return ""


def resolve_location(
    city,
    region="",
    *,
    cache_dir=None,
    timeout=8,
    offline=False,
    refresh=False,
    geocode_fn=None,
    zh_lookup_fn=None,
):
    """Resolve city/admin/country/zh_city metadata with caching and safe fallback.

    Never raises network or geocoding errors so news collection never fails.
    """
    parsed = parse_city_string(city, region)
    raw = parsed["raw"]
    if not raw:
        return {**parsed, "zh_city": "", "is_china": False}

    cache_key = f"loc:{raw.casefold()}|{parsed['region']}"
    cfile = _cache_file(cache_dir, cache_key)
    cached = None if (refresh or not cfile) else _read_geo_cache(cfile)
    if cached is not None:
        return dict(cached)

    resolved_city = parsed["city"]
    admin1 = parsed["admin1"]
    country = parsed["country"]
    geo_fn = geocode_fn or weather.openmeteo_geocode

    if not offline:
        try:
            geo = geo_fn(raw, timeout=timeout)
            if isinstance(geo, dict):
                if isinstance(geo.get("city"), str) and geo["city"].strip():
                    resolved_city = geo["city"].strip()
                if isinstance(geo.get("admin1"), str) and geo["admin1"].strip():
                    admin1 = geo["admin1"].strip()
                if isinstance(geo.get("country"), str) and geo["country"].strip():
                    cc = geo["country"].strip().upper()
                    country = "GB" if cc == "UK" else cc
        except Exception:
            pass

    is_china = weather.is_mainland_china(
        region=parsed["region"], country=country, timezone=""
    )
    zh_city = ""
    if is_china or _CJK_RE.search(resolved_city) or _CJK_RE.search(parsed["city"]):
        if _CJK_RE.search(parsed["city"]):
            cand = parsed["city"].strip()
            zh_city = cand.removesuffix("市") if len(cand) > 2 else cand
        elif _CJK_RE.search(resolved_city):
            cand = resolved_city.strip()
            zh_city = cand.removesuffix("市") if len(cand) > 2 else cand
        else:
            zh_city = (
                _CHINA_CITY_ZH.get(parsed["city"].casefold())
                or _CHINA_CITY_ZH.get(resolved_city.casefold())
                or ""
            )
            if not zh_city and not offline:
                lookup = zh_lookup_fn or _lookup_china_zh_name
                try:
                    zh_city = lookup(parsed["city"], timeout=timeout) or ""
                except Exception:
                    zh_city = ""

    result = {
        "raw": raw,
        "city": resolved_city or parsed["city"],
        "zh_city": zh_city,
        "admin1": admin1,
        "country": country,
        "region": "mainland-china" if is_china else "global",
        "is_china": is_china,
    }
    if not offline and cfile is not None:
        _write_geo_cache(cfile, result)
    return result


def location_terms(location):
    """Terms that confirm a search result belongs to the user's city/metro."""
    terms = []
    for raw in (location.get("zh_city"), location.get("city")):
        val = (raw or "").strip()
        if val and val.casefold() not in {t.casefold() for t in terms}:
            terms.append(val)
    city_key = (location.get("city") or "").strip().casefold()
    raw_first = (location.get("raw") or "").split(",")[0].strip().casefold()
    for key in (city_key, raw_first):
        for alias in _CITY_ALIASES.get(key, ()):
            if alias.casefold() not in {t.casefold() for t in terms}:
                terms.append(alias)
    return tuple(terms)


def _wrong_place_pattern(location):
    """Filter out obvious homonym cities in other countries (e.g. London, OH for London, GB)."""
    city = (location.get("city") or "").strip()
    country = (location.get("country") or "").upper()
    if not city or not country:
        return None
    escaped = re.escape(city)
    if country == "GB" and city.casefold() == "london":
        return re.compile(
            rf"\b{escaped}\s*,\s*(?:OH|Ohio|KY|Kentucky|ON|Ontario|TX|Texas|AR|Arkansas)\b",
            re.IGNORECASE,
        )
    if country == "GB":
        return re.compile(
            rf"\b{escaped}\s*,\s*(?:OH|MA|MD|NY|PA|VA|TX|CA|WA|OR|MI|MN|WI|IL|IN|KY|NC|SC|GA|FL|AL|TN|MO|IA|KS|NE|OK|AR|LA|MS|CO|UT|AZ|NM|NV|ID|MT|WY|ND|SD|AK|HI|ON|Ontario|BC|Alberta)\b"
        )
    if country == "US":
        admin1 = (location.get("admin1") or "").strip()
        if admin1 and city.casefold() in (
            "cambridge",
            "oxford",
            "manchester",
            "birmingham",
            "york",
            "richmond",
        ):
            return re.compile(
                rf"\b{escaped}\s*,\s*(?:UK|England|Ontario)\b", re.IGNORECASE
            )
    return None


def _matches_location(text, terms):
    if not terms:
        return True
    haystack = text or ""
    folded = haystack.casefold()
    for term in terms:
        if _CJK_RE.search(term):
            if term in haystack:
                return True
        else:
            if re.search(
                rf"(?<![A-Za-z0-9]){re.escape(term.casefold())}(?![A-Za-z0-9])", folded
            ):
                return True
    return False


def _bing_rss_url(query, market=""):
    params = [
        ("q", query),
        ("format", "rss"),
        ("qft", 'sortbydate="1"'),
    ]
    if market:
        params.append(("mkt", market))
    return "https://www.bing.com/news/search?" + urllib.parse.urlencode(params)


def build_life_feeds(location):
    """Build keyless local feed specs (curated regional RSS + Bing News RSS queries)."""
    city = (location.get("city") or "").strip()
    zh_city = (location.get("zh_city") or "").strip()
    admin1 = (location.get("admin1") or "").strip()
    country = (location.get("country") or "").upper()
    is_china = bool(location.get("is_china"))

    if not city and not zh_city:
        return []

    loc_terms = location_terms(location)
    wrong_re = _wrong_place_pattern(location)
    feeds = []

    # 1. Curated regional RSS feeds (live-verified).
    city_keys = []
    for cand in (city, (location.get("raw") or "").split(",")[0].strip()):
        k = cand.casefold()
        if k and k not in city_keys:
            city_keys.append(k)

    matched_city_feed = False
    for k in city_keys:
        if (country, k) in _CURATED_CITY_FEEDS:
            matched_city_feed = True
            for spec in _CURATED_CITY_FEEDS[(country, k)]:
                feeds.append(
                    {
                        **spec,
                        "section": "life",
                        "role": "journalism",
                        "is_bing": False,
                        "location_terms": None,  # Metro feed is already city-scoped.
                        "wrong_place_re": wrong_re,
                    }
                )
            break

    if country == "GB" and not matched_city_feed:
        nation = _CURATED_UK_NATION_FEEDS.get(admin1.casefold())
        if nation:
            feeds.append(
                {
                    **nation,
                    "section": "life",
                    "role": "journalism",
                    "is_bing": False,
                    # Nation-wide feed: require city mention so small towns stay quiet when nothing local happened.
                    "location_terms": loc_terms,
                    "wrong_place_re": wrong_re,
                }
            )

    # 2. Keyless arbitrary-city RSS search via Bing News RSS (direct publisher URLs via url= param).
    if is_china:
        query_city = zh_city or city
        # Note: omit mkt=zh-CN / cc=CN because Bing redirects those params to an HTML page.
        for suffix, label in (
            ("地铁", "transit"),
            ("交通", "traffic"),
            ("天气", "weather"),
            ("民生", "civic"),
        ):
            feeds.append(
                {
                    "name": f"Bing Life ({query_city} {label})",
                    "url": _bing_rss_url(f"{query_city} {suffix}"),
                    "section": "life",
                    "lean": "unrated",
                    "role": "journalism",
                    "priority": 0,
                    "is_bing": True,
                    "location_terms": loc_terms,
                    "wrong_place_re": wrong_re,
                }
            )
    else:
        market = _BING_MARKETS.get(country, "")
        transit_word = (
            "train"
            if country == "JP"
            else ("transport" if country in _TRANSPORT_COUNTRIES else "transit")
        )
        for topic in (transit_word, "traffic", "weather"):
            feeds.append(
                {
                    "name": f"Bing Life ({city} {topic})",
                    "url": _bing_rss_url(f"{city} {topic}", market=market),
                    "section": "life",
                    "lean": "unrated",
                    "role": "journalism",
                    "priority": 0,
                    "is_bing": True,
                    "location_terms": loc_terms,
                    "wrong_place_re": wrong_re,
                }
            )

    return feeds


def _rss_pubdate(text):
    import email.utils

    try:
        return email.utils.parsedate_to_datetime(text)
    except (TypeError, ValueError, OverflowError):
        return None


def _iso_pubdate(text):
    import datetime as dt

    try:
        return dt.datetime.fromisoformat((text or "").strip().replace("Z", "+00:00"))
    except (ValueError, AttributeError):
        return None


def _domain_of(url):
    try:
        return (urllib.parse.urlparse(url).hostname or "").lower().removeprefix("www.")
    except ValueError:
        return ""


def _extract_bing_field(item, local_name):
    for child in item:
        tag = child.tag
        if tag == local_name or tag.endswith("}" + local_name):
            val = (child.text or "").strip()
            if val:
                return val
    return ""


def _extract_item_image(item):
    bing_img = _extract_bing_field(item, "Image")
    if bing_img:
        bing_img = "https:" + bing_img if bing_img.startswith("//") else bing_img
        if bing_img.startswith("https://") and len(bing_img) <= 2000:
            return bing_img
    for ns in (
        "{http://search.yahoo.com/mrss/}",
        "{http://www.rssboard.org/media-rss}",
    ):
        for elem in item.iter(ns + "thumbnail"):
            url = (elem.get("url") or "").strip()
            if url.startswith("https://") and len(url) <= 2000:
                return url
        for elem in item.iter(ns + "content"):
            if elem.get("medium") == "image" or (elem.get("type") or "").startswith(
                "image/"
            ):
                url = (elem.get("url") or "").strip()
                if url.startswith("https://") and len(url) <= 2000:
                    return url
    for elem in item.iter("enclosure"):
        if (elem.get("type") or "").startswith("image/"):
            url = (elem.get("url") or "").strip()
            if url.startswith("https://") and len(url) <= 2000:
                return url
    return None


def fetch_life_rss(
    url,
    timeout,
    fetch,
    *,
    is_bing=False,
    location_terms=None,
    wrong_place_re=None,
):
    """Fetch and safely parse a local RSS feed with redirect decoding & relevance filtering."""
    if not _is_public_url(url, require_https=True):
        raise ValueError("unsafe life feed URL")
    data = fetch(url, timeout)
    if len(data) > MAX_BYTES:
        raise ValueError("response exceeds 4 MiB limit")
    stripped = data.lstrip(b"\xef\xbb\xbf \r\n\t")
    if not stripped.startswith(b"<") or _XML_UNSAFE_RE.search(stripped[:4096]):
        raise ValueError("invalid or unsafe XML feed")
    root = ET.fromstring(stripped)
    if root.tag not in (
        "rss",
        "{http://www.w3.org/1999/02/22-rdf-syntax-ns#}RDF",
        "{http://www.w3.org/2005/Atom}feed",
    ):
        raise ValueError("unrecognized feed format")

    # Import plain_text/clean_title lazily to avoid circular imports with news.py.
    from .news import clean_title, plain_text

    items = []
    for item in root.iter():
        if item.tag not in ("item", "{http://purl.org/rss/1.0/}item"):
            continue
        ns = "{http://purl.org/rss/1.0/}" if item.tag.startswith("{") else ""
        title = clean_title(item.findtext(ns + "title") or "")
        raw_link = (item.findtext(ns + "link") or "").strip()
        pub = _rss_pubdate((item.findtext("pubDate") or "").strip())
        pub = pub or _iso_pubdate(
            item.findtext("{http://purl.org/dc/elements/1.1/}date")
        )
        if not title or not raw_link:
            continue
        link = decode_redirect_url(raw_link)
        if not link:
            continue
        domain = _domain_of(link)
        if domain in _FORECAST_WIDGET_DOMAINS or _FORECAST_SPAM_RE.search(title):
            continue
        description = item.findtext(ns + "description") or ""
        summary = plain_text(description, 600)
        combined = f"{title} {summary}"
        if wrong_place_re and wrong_place_re.search(combined):
            continue
        if location_terms and not _matches_location(combined, location_terms):
            continue
        entry = {
            "title": title,
            "url": link,
            "published": pub,
            "summary": summary,
        }
        if is_bing:
            publisher = clean_title(_extract_bing_field(item, "Source"))
            if publisher:
                entry["publisher"] = publisher
            elif domain:
                entry["publisher"] = domain
        image = _extract_item_image(item)
        if image:
            entry["image"] = image
        items.append(entry)
    return items[:200]
