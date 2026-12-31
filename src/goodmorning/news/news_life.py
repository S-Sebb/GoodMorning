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
import stat
import tempfile
import time
import urllib.parse
import xml.etree.ElementTree as ET
from pathlib import Path

from goodmorning import weather

from .news_cache import MAX_BYTES

GEOCODE_CACHE_TTL = 30 * 86400
_GEO_CACHE_MAX_BYTES = 16384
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

# Unambiguous offline Pinyin -> Simplified Chinese fallback for major Chinese cities
# (homonyms like Suzhou/Fuzhou/Taizhou/Yulin/Yichun live in _CHINA_PROVINCE_CITY_ZH).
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
    "changsha": "长沙",
    "qingdao": "青岛",
    "xiamen": "厦门",
    "dalian": "大连",
    "ningbo": "宁波",
    "hefei": "合肥",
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

# Province-qualified disambiguation for Chinese Pinyin homonyms.
_CHINA_PROVINCE_CITY_ZH = {
    ("suzhou", "jiangsu"): "苏州",
    ("suzhou", "江苏"): "苏州",
    ("suzhou", "anhui"): "宿州",
    ("suzhou", "安徽"): "宿州",
    ("fuzhou", "fujian"): "福州",
    ("fuzhou", "福建"): "福州",
    ("fuzhou", "jiangxi"): "抚州",
    ("fuzhou", "江西"): "抚州",
    ("taizhou", "jiangsu"): "泰州",
    ("taizhou", "江苏"): "泰州",
    ("taizhou", "zhejiang"): "台州",
    ("taizhou", "浙江"): "台州",
    ("yulin", "guangxi"): "玉林",
    ("yulin", "广西"): "玉林",
    ("yulin", "shaanxi"): "榆林",
    ("yulin", "陕西"): "榆林",
    ("yichun", "jiangxi"): "宜春",
    ("yichun", "江西"): "宜春",
    ("yichun", "heilongjiang"): "伊春",
    ("yichun", "黑龙江"): "伊春",
}

_CHINA_ADMIN1_ZH = {
    "anhui": "安徽",
    "beijing": "北京",
    "chongqing": "重庆",
    "fujian": "福建",
    "gansu": "甘肃",
    "guangdong": "广东",
    "guangxi": "广西",
    "guizhou": "贵州",
    "hainan": "海南",
    "hebei": "河北",
    "heilongjiang": "黑龙江",
    "henan": "河南",
    "hubei": "湖北",
    "hunan": "湖南",
    "inner mongolia": "内蒙古",
    "jiangsu": "江苏",
    "jiangxi": "江西",
    "jilin": "吉林",
    "liaoning": "辽宁",
    "ningxia": "宁夏",
    "qinghai": "青海",
    "shaanxi": "陕西",
    "shandong": "山东",
    "shanghai": "上海",
    "shanxi": "山西",
    "sichuan": "四川",
    "tianjin": "天津",
    "tibet": "西藏",
    "xinjiang": "新疆",
    "yunnan": "云南",
    "zhejiang": "浙江",
}

# Country-scoped metro / transit / local aliases so homonyms (e.g. London, ON vs London, GB)
# never inherit foreign transit/airport aliases.
_CITY_ALIASES = {
    ("GB", "london"): (
        "london",
        "tfl",
        "london underground",
        "overground",
        "elizabeth line",
        "dlr",
        "heathrow",
        "gatwick",
    ),
    ("GB", "manchester"): ("manchester", "greater manchester", "metrolink", "salford"),
    ("GB", "birmingham"): ("birmingham", "west midlands"),
    ("GB", "edinburgh"): ("edinburgh", "lothian"),
    ("GB", "glasgow"): ("glasgow", "strathclyde"),
    ("US", "seattle"): (
        "seattle",
        "king county",
        "puget sound",
        "sound transit",
        "sea-tac",
        "seatac",
        "wsdot",
        "sdot",
    ),
    ("US", "new york"): (
        "new york",
        "nyc",
        "manhattan",
        "brooklyn",
        "queens",
        "bronx",
        "mta",
    ),
    ("US", "san francisco"): ("san francisco", "bay area", "bart", "muni", "caltrain"),
    ("US", "los angeles"): ("los angeles", "la metro", "socal", "lax"),
    ("US", "chicago"): ("chicago", "cta", "metra", "cook county"),
    ("US", "boston"): ("boston", "mbta", "greater boston"),
    ("US", "washington"): ("washington", "d.c.", "wmata"),
    ("CA", "toronto"): ("toronto", "ttc", "gta", "go transit"),
    ("CA", "vancouver"): (
        "vancouver",
        "translink",
        "lower mainland",
        "metro vancouver",
    ),
    ("CA", "montreal"): ("montreal", "montréal", "stm"),
    ("CA", "montréal"): ("montreal", "montréal", "stm"),
    ("AU", "melbourne"): ("melbourne", "victoria", "ptv", "yarra trams"),
    ("AU", "sydney"): ("sydney", "nsw", "transport for nsw"),
    ("JP", "tokyo"): (
        "tokyo",
        "shibuya",
        "shinjuku",
        "yamanote",
        "haneda",
        "narita",
        "tokaido shinkansen",
    ),
    ("CN", "shanghai"): ("上海", "申城", "抵沪", "在沪", "返沪", "浦东", "虹桥"),
    ("CN", "上海"): ("上海", "申城", "抵沪", "在沪", "返沪", "浦东", "虹桥"),
    ("CN", "beijing"): ("北京", "京城", "进京", "离京", "返京", "首都机场", "大兴机场"),
    ("CN", "北京"): ("北京", "京城", "进京", "离京", "返京", "首都机场", "大兴机场"),
    ("CN", "guangzhou"): ("广州", "羊城", "穗", "白云机场"),
    ("CN", "广州"): ("广州", "羊城", "穗", "白云机场"),
    ("CN", "shenzhen"): ("深圳", "鹏城", "宝安机场"),
    ("CN", "深圳"): ("深圳", "鹏城", "宝安机场"),
    ("CN", "chengdu"): ("成都", "蓉城", "天府机场", "双流机场"),
    ("CN", "成都"): ("成都", "蓉城", "天府机场", "双流机场"),
    ("CN", "hangzhou"): ("杭州", "萧山机场"),
    ("CN", "杭州"): ("杭州", "萧山机场"),
    ("CN", "chongqing"): ("重庆", "渝", "江北机场"),
    ("CN", "重庆"): ("重庆", "渝", "江北机场"),
    ("CN", "wuhan"): ("武汉", "天河机场"),
    ("CN", "武汉"): ("武汉", "天河机场"),
    ("CN", "nanjing"): ("南京", "禄口机场"),
    ("CN", "南京"): ("南京", "禄口机场"),
    ("CN", "tianjin"): ("天津", "滨海机场"),
    ("CN", "天津"): ("天津", "滨海机场"),
    ("CN", "xi'an"): ("西安", "咸阳机场"),
    ("CN", "xian"): ("西安", "咸阳机场"),
    ("CN", "西安"): ("西安", "咸阳机场"),
}

# Primary globally unambiguous metros whose bare city name + market is cleanest for Bing search.
# Other cities with a distinct admin1 (e.g. Springfield, Illinois vs Springfield, Missouri;
# London, Ontario; Birmingham, Alabama) include admin1 in their search query.
_PRIMARY_UNAMBIGUOUS_METROS = frozenset(
    {
        ("GB", "london"),
        ("US", "new york"),
        ("US", "seattle"),
        ("US", "chicago"),
        ("US", "los angeles"),
        ("US", "san francisco"),
        ("US", "boston"),
        ("US", "houston"),
        ("US", "miami"),
        ("US", "atlanta"),
        ("US", "denver"),
        ("CA", "toronto"),
        ("CA", "vancouver"),
        ("CA", "montreal"),
        ("CA", "montréal"),
        ("CA", "calgary"),
        ("CA", "ottawa"),
        ("AU", "sydney"),
        ("AU", "melbourne"),
        ("AU", "brisbane"),
        ("AU", "perth"),
        ("JP", "tokyo"),
        ("JP", "osaka"),
        ("FR", "paris"),
        ("DE", "berlin"),
        ("DE", "munich"),
    }
)

_US_STATES = {
    "alabama": "AL",
    "alaska": "AK",
    "arizona": "AZ",
    "arkansas": "AR",
    "california": "CA",
    "colorado": "CO",
    "connecticut": "CT",
    "delaware": "DE",
    "district of columbia": "DC",
    "florida": "FL",
    "georgia": "GA",
    "hawaii": "HI",
    "idaho": "ID",
    "illinois": "IL",
    "indiana": "IN",
    "iowa": "IA",
    "kansas": "KS",
    "kentucky": "KY",
    "louisiana": "LA",
    "maine": "ME",
    "maryland": "MD",
    "massachusetts": "MA",
    "michigan": "MI",
    "minnesota": "MN",
    "mississippi": "MS",
    "missouri": "MO",
    "montana": "MT",
    "nebraska": "NE",
    "nevada": "NV",
    "new hampshire": "NH",
    "new jersey": "NJ",
    "new mexico": "NM",
    "new york": "NY",
    "north carolina": "NC",
    "north dakota": "ND",
    "ohio": "OH",
    "oklahoma": "OK",
    "oregon": "OR",
    "pennsylvania": "PA",
    "rhode island": "RI",
    "south carolina": "SC",
    "south dakota": "SD",
    "tennessee": "TN",
    "texas": "TX",
    "utah": "UT",
    "vermont": "VT",
    "virginia": "VA",
    "washington": "WA",
    "west virginia": "WV",
    "wisconsin": "WI",
    "wyoming": "WY",
}

_CA_PROVINCES = {
    "alberta": "AB",
    "british columbia": "BC",
    "manitoba": "MB",
    "new brunswick": "NB",
    "newfoundland and labrador": "NL",
    "nova scotia": "NS",
    "ontario": "ON",
    "prince edward island": "PE",
    "quebec": "QC",
    "québec": "QC",
    "saskatchewan": "SK",
}

# Live-verified curated city/metro regional RSS feeds.
# Feeds with multi_city=True cover a county, province, or multi-city region beyond a single metro
# and apply locality filtering so residents do not receive unrelated towns' disruptions.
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
            "multi_city": True,
        },
    ],
    ("GB", "salford"): [
        {
            "name": "BBC Manchester",
            "url": "https://feeds.bbci.co.uk/news/england/manchester/rss.xml",
            "lean": "center",
            "priority": 1,
            "multi_city": True,
        },
    ],
    ("GB", "birmingham"): [
        {
            "name": "BBC Birmingham",
            "url": "https://feeds.bbci.co.uk/news/england/birmingham_and_black_country/rss.xml",
            "lean": "center",
            "priority": 1,
            "multi_city": True,
        },
    ],
    ("GB", "bristol"): [
        {
            "name": "BBC Bristol",
            "url": "https://feeds.bbci.co.uk/news/england/bristol/rss.xml",
            "lean": "center",
            "priority": 1,
            "multi_city": True,
        },
    ],
    ("GB", "bath"): [
        {
            "name": "BBC Bristol",
            "url": "https://feeds.bbci.co.uk/news/england/bristol/rss.xml",
            "lean": "center",
            "priority": 1,
            "multi_city": True,
        },
    ],
    ("GB", "leeds"): [
        {
            "name": "BBC Leeds",
            "url": "https://feeds.bbci.co.uk/news/england/leeds_and_west_yorkshire/rss.xml",
            "lean": "center",
            "priority": 1,
            "multi_city": True,
        },
    ],
    ("GB", "liverpool"): [
        {
            "name": "BBC Merseyside",
            "url": "https://feeds.bbci.co.uk/news/england/merseyside/rss.xml",
            "lean": "center",
            "priority": 1,
            "multi_city": True,
        },
    ],
    ("GB", "cambridge"): [
        {
            "name": "BBC Cambridgeshire",
            "url": "https://feeds.bbci.co.uk/news/england/cambridgeshire/rss.xml",
            "lean": "center",
            "priority": 1,
            "multi_city": True,
        },
    ],
    ("GB", "oxford"): [
        {
            "name": "BBC Oxford",
            "url": "https://feeds.bbci.co.uk/news/england/oxford/rss.xml",
            "lean": "center",
            "priority": 1,
            "multi_city": True,
        },
    ],
    ("GB", "edinburgh"): [
        {
            "name": "BBC Edinburgh",
            "url": "https://feeds.bbci.co.uk/news/scotland/edinburgh_east_and_fife/rss.xml",
            "lean": "center",
            "priority": 1,
            "multi_city": True,
        },
    ],
    ("GB", "glasgow"): [
        {
            "name": "BBC Glasgow",
            "url": "https://feeds.bbci.co.uk/news/scotland/glasgow_and_west/rss.xml",
            "lean": "center",
            "priority": 1,
            "multi_city": True,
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
            "multi_city": True,
        },
    ],
    ("CA", "victoria"): [
        {
            "name": "CBC BC",
            "url": "https://www.cbc.ca/webfeed/rss/rss-canada-britishcolumbia",
            "lean": "unrated",
            "priority": 1,
            "multi_city": True,
        },
    ],
    ("CA", "montreal"): [
        {
            "name": "CBC Montreal",
            "url": "https://www.cbc.ca/webfeed/rss/rss-canada-montreal",
            "lean": "unrated",
            "priority": 1,
            "multi_city": True,
        },
    ],
    ("CA", "montréal"): [
        {
            "name": "CBC Montreal",
            "url": "https://www.cbc.ca/webfeed/rss/rss-canada-montreal",
            "lean": "unrated",
            "priority": 1,
            "multi_city": True,
        },
    ],
    ("CA", "calgary"): [
        {
            "name": "CBC Calgary",
            "url": "https://www.cbc.ca/webfeed/rss/rss-canada-calgary",
            "lean": "unrated",
            "priority": 1,
            "multi_city": True,
        },
    ],
    ("CA", "ottawa"): [
        {
            "name": "CBC Ottawa",
            "url": "https://www.cbc.ca/webfeed/rss/rss-canada-ottawa",
            "lean": "unrated",
            "priority": 1,
            "multi_city": True,
        },
    ],
    ("AU", "melbourne"): [
        {
            "name": "ABC Melbourne",
            "url": "https://www.abc.net.au/news/feed/54242/rss.xml",
            "lean": "unrated",
            "priority": 1,
            "multi_city": True,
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


def _looks_like_numeric_ip_shorthand(host):
    """True for non-dotted or numeric/hex/octal IPv4 shorthand hosts like 127.1, 2130706433, 0x7f000001."""
    labels = host.split(".")
    if not labels or len(labels) > 4:
        return False
    for label in labels:
        if not label:
            return True
        try:
            int(label, 0)
        except ValueError:
            return False
    return True


def _is_public_url(url, *, require_https=False):
    if not isinstance(url, str):
        return False
    raw = url.strip()
    if not raw or len(raw) > 2000:
        return False
    try:
        parts = urllib.parse.urlsplit(raw)
        port = parts.port
    except ValueError:
        return False
    if port is not None and not 1 <= port <= 65535:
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
    if addr is not None:
        return bool(addr.is_global)
    if _looks_like_numeric_ip_shorthand(host):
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
    if host in _BING_CLICK_HOSTS:
        if "apiclick" not in parts.path.lower():
            return ""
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


def _valid_cached_location(data):
    if not isinstance(data, dict):
        return False
    str_keys = ("raw", "city", "zh_city", "admin1", "country", "region")
    if any(not isinstance(data.get(k), str) for k in str_keys):
        return False
    if type(data.get("is_china")) is not bool:
        return False
    return True


def _read_geo_cache(path):
    if not path:
        return None
    flags = os.O_RDONLY | getattr(os, "O_NOFOLLOW", 0) | getattr(os, "O_NONBLOCK", 0)
    try:
        fd = os.open(path, flags)
    except OSError:
        return None
    try:
        if not stat.S_ISREG(os.fstat(fd).st_mode):
            return None
        with os.fdopen(fd, "rb") as handle:
            fd = -1
            raw = handle.read(_GEO_CACHE_MAX_BYTES + 1)
        if len(raw) > _GEO_CACHE_MAX_BYTES:
            return None
        obj = json.loads(raw)
        if (
            isinstance(obj, dict)
            and obj.get("v") == 1
            and type(obj.get("fetched_at")) in (int, float)
            and 0 <= time.time() - obj["fetched_at"] < GEOCODE_CACHE_TTL
            and _valid_cached_location(obj.get("data"))
        ):
            return obj["data"]
    except (OSError, ValueError):
        return None
    finally:
        if fd >= 0:
            try:
                os.close(fd)
            except OSError:
                pass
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


def _admin1_matches_zh(target_admin1, candidate_admin1):
    if not target_admin1 or not candidate_admin1:
        return False
    t = target_admin1.strip().casefold()
    c = candidate_admin1.strip().casefold()
    if t == c or t in c or c in t:
        return True
    mapped = _CHINA_ADMIN1_ZH.get(t)
    if mapped and mapped in candidate_admin1:
        return True
    return False


def _lookup_china_zh_name(
    city_name, *, admin1="", latitude=None, longitude=None, timeout=8
):
    """Resolve an ASCII Chinese city name to Simplified Chinese via Open-Meteo,
    disambiguating homonyms (e.g. Suzhou Anhui vs Suzhou Jiangsu) by coordinates and admin1."""
    q = urllib.parse.urlencode(
        {"name": city_name, "count": 10, "language": "zh", "format": "json"}
    )
    data = weather.http_get_json(
        "https://geocoding-api.open-meteo.com/v1/search?" + q, timeout=timeout
    )
    cn_candidates = []
    for item in data.get("results") or []:
        if not isinstance(item, dict):
            continue
        if str(item.get("country_code", "")).upper() != "CN":
            continue
        name = str(item.get("name") or "").strip()
        if not name or not _CJK_RE.search(name):
            continue
        cn_candidates.append(item)
    if not cn_candidates:
        return ""

    # 1. Prefer closest coordinate match when geocode coordinates are available.
    if latitude is not None and longitude is not None:
        best = None
        best_dist = float("inf")
        for item in cn_candidates:
            ilat, ilon = item.get("latitude"), item.get("longitude")
            if isinstance(ilat, (int, float)) and isinstance(ilon, (int, float)):
                dist = weather.haversine_km(latitude, longitude, ilat, ilon)
                if dist < best_dist:
                    best_dist = dist
                    best = item
        if best is not None and best_dist <= 60.0:
            name = str(best["name"]).strip()
            return name.removesuffix("市") if len(name) > 2 else name

    # 2. Match province / admin1 when provided.
    if admin1:
        for item in cn_candidates:
            if _admin1_matches_zh(admin1, str(item.get("admin1") or "")):
                name = str(item["name"]).strip()
                return name.removesuffix("市") if len(name) > 2 else name
        # Admin1 was explicitly given and did not match any candidate: do not guess a wrong province.
        return ""

    name = str(cn_candidates[0]["name"]).strip()
    return name.removesuffix("市") if len(name) > 2 else name


def _offline_china_zh_name(city_name, admin1=""):
    key = (city_name or "").strip().casefold()
    if not key:
        return ""
    if admin1:
        a = admin1.strip().casefold()
        mapped_admin = _CHINA_ADMIN1_ZH.get(a, "")
        for cand_admin in (a, mapped_admin):
            if cand_admin and (key, cand_admin) in _CHINA_PROVINCE_CITY_ZH:
                return _CHINA_PROVINCE_CITY_ZH[(key, cand_admin)]
    return _CHINA_CITY_ZH.get(key, "")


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

    Never raises network or geocoding errors so news collection never fails,
    and never caches failed/degraded fallback results.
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
    latitude = None
    longitude = None
    geo_fn = geocode_fn or weather.openmeteo_geocode
    geo_ok = False

    if not offline:
        try:
            geo = geo_fn(raw, timeout=timeout)
            if isinstance(geo, dict) and (geo.get("city") or geo.get("country")):
                geo_ok = True
                if isinstance(geo.get("city"), str) and geo["city"].strip():
                    resolved_city = geo["city"].strip()
                if isinstance(geo.get("admin1"), str) and geo["admin1"].strip():
                    admin1 = geo["admin1"].strip()
                if isinstance(geo.get("country"), str) and geo["country"].strip():
                    cc = geo["country"].strip().upper()
                    country = "GB" if cc == "UK" else cc
                if isinstance(geo.get("latitude"), (int, float)) and isinstance(
                    geo.get("longitude"), (int, float)
                ):
                    latitude = float(geo["latitude"])
                    longitude = float(geo["longitude"])
        except Exception:
            geo_ok = False

    is_china = weather.is_mainland_china(
        region=parsed["region"], country=country, timezone=""
    )
    zh_city = ""
    zh_ok = True
    if is_china or _CJK_RE.search(resolved_city) or _CJK_RE.search(parsed["city"]):
        if _CJK_RE.search(parsed["city"]):
            cand = parsed["city"].strip()
            zh_city = cand.removesuffix("市") if len(cand) > 2 else cand
        elif _CJK_RE.search(resolved_city):
            cand = resolved_city.strip()
            zh_city = cand.removesuffix("市") if len(cand) > 2 else cand
        else:
            zh_city = _offline_china_zh_name(
                parsed["city"], admin1
            ) or _offline_china_zh_name(resolved_city, admin1)
            if not zh_city and not offline:
                zh_ok = False
                lookup = zh_lookup_fn or _lookup_china_zh_name
                try:
                    if zh_lookup_fn is not None:
                        zh_city = lookup(parsed["city"], timeout=timeout) or ""
                    else:
                        zh_city = (
                            lookup(
                                parsed["city"],
                                admin1=admin1,
                                latitude=latitude,
                                longitude=longitude,
                                timeout=timeout,
                            )
                            or ""
                        )
                    zh_ok = bool(zh_city)
                except Exception:
                    zh_city = ""
                    zh_ok = False

    result = {
        "raw": raw,
        "city": resolved_city or parsed["city"],
        "zh_city": zh_city,
        "admin1": admin1,
        "country": country,
        "region": "mainland-china" if is_china else "global",
        "is_china": is_china,
    }
    if not offline and cfile is not None and geo_ok and zh_ok:
        _write_geo_cache(cfile, result)
    return result


def location_terms(location):
    """Country-scoped terms that confirm a search result belongs to the user's city/metro."""
    terms = []
    seen = set()

    def add(val):
        cleaned = (val or "").strip()
        if cleaned and cleaned.casefold() not in seen:
            seen.add(cleaned.casefold())
            terms.append(cleaned)

    country = (location.get("country") or "").upper()
    if not country and location.get("is_china"):
        country = "CN"

    add(location.get("zh_city"))
    add(location.get("city"))

    lookup_keys = [
        (location.get("zh_city") or "").strip().casefold(),
        (location.get("city") or "").strip().casefold(),
        (location.get("raw") or "").split(",")[0].strip().casefold(),
    ]
    for key in lookup_keys:
        if not key:
            continue
        for alias in _CITY_ALIASES.get((country, key), ()):
            add(alias)
    return tuple(terms)


def _needs_admin1_in_query(location):
    city = (location.get("city") or "").strip()
    admin1 = (location.get("admin1") or "").strip()
    country = (location.get("country") or "").upper()
    if not city or not admin1:
        return False
    if admin1.casefold() == city.casefold():
        return False
    if (country, city.casefold()) in _PRIMARY_UNAMBIGUOUS_METROS:
        return False
    return True


def _compile_wrong_place_re(city, upper_codes, full_names):
    """Match city (case-insensitive) followed by ', ' and either a strictly uppercase
    2-letter postal code or a case-insensitive full state/province/country name.

    Keeping 2-letter codes case-sensitive prevents English prose like
    'London, in a severe weather warning' or 'London, on Monday' from matching IN/ON.
    """
    escaped = re.escape(city)
    branches = []
    if upper_codes:
        codes = "|".join(re.escape(c) for c in sorted(set(upper_codes)))
        branches.append(f"(?:{codes})")
    if full_names:
        names = "|".join(re.escape(n) for n in sorted(set(full_names)))
        branches.append(f"(?i:{names})")
    if not branches:
        return None
    return re.compile(rf"\b(?i:{escaped})\s*,\s*(?:{'|'.join(branches)})\b")


def _wrong_place_pattern(location):
    """Filter out obvious homonym cities in other states/provinces/countries."""
    city = (location.get("city") or "").strip()
    country = (location.get("country") or "").upper()
    admin1 = (location.get("admin1") or "").strip()
    if not city or not country:
        return None
    all_us_codes = sorted(_US_STATES.values())
    all_ca_codes = sorted(set(_CA_PROVINCES.values()))
    all_us_names = sorted(_US_STATES.keys())
    all_ca_names = sorted(_CA_PROVINCES.keys())

    if country == "GB":
        return _compile_wrong_place_re(
            city,
            [*all_us_codes, *all_ca_codes],
            [*all_us_names, *all_ca_names],
        )

    if country == "US":
        own_norm = admin1.casefold()
        own_code = _US_STATES.get(own_norm, admin1.upper() if len(admin1) == 2 else "")
        codes = ["UK", *all_ca_codes]
        names = ["England", "Scotland", "Wales", *all_ca_names]
        if own_code:
            for name, code in _US_STATES.items():
                if code != own_code:
                    codes.append(code)
                    names.append(name)
        return _compile_wrong_place_re(city, codes, names)

    if country == "CA":
        own_norm = admin1.casefold()
        own_code = _CA_PROVINCES.get(
            own_norm, admin1.upper() if len(admin1) == 2 else ""
        )
        codes = ["UK", *all_us_codes]
        names = ["England", "Scotland", "Wales", *all_us_names]
        if own_code:
            for name, code in _CA_PROVINCES.items():
                if code != own_code:
                    codes.append(code)
                    names.append(name)
        return _compile_wrong_place_re(city, codes, names)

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
                multi_city = bool(spec.get("multi_city"))
                feed_entry = {
                    key: value for key, value in spec.items() if key != "multi_city"
                }
                feeds.append(
                    {
                        **feed_entry,
                        "section": "life",
                        "role": "journalism",
                        "is_bing": False,
                        # Multi-city regional feeds (e.g. CBC BC) filter to the user's city.
                        "location_terms": loc_terms if multi_city else None,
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
        query_place = f"{city} {admin1}" if _needs_admin1_in_query(location) else city
        transit_word = (
            "train"
            if country == "JP"
            else ("transport" if country in _TRANSPORT_COUNTRIES else "transit")
        )
        for topic in (transit_word, "traffic", "weather"):
            feeds.append(
                {
                    "name": f"Bing Life ({query_place} {topic})",
                    "url": _bing_rss_url(f"{query_place} {topic}", market=market),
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


_BING_THUMB_HOSTS = frozenset({"www.bing.com", "th.bing.com", "cn.bing.com"})


def _extract_item_image(item):
    bing_img = _extract_bing_field(item, "Image")
    if bing_img:
        bing_img = "https:" + bing_img if bing_img.startswith("//") else bing_img
        if bing_img.startswith("http://"):
            try:
                parsed = urllib.parse.urlparse(bing_img)
                if (parsed.hostname or "").lower() in _BING_THUMB_HOSTS and (
                    parsed.path == "/th" or parsed.path.startswith("/th/")
                ):
                    bing_img = urllib.parse.urlunparse(parsed._replace(scheme="https"))
            except ValueError:
                bing_img = ""
        if _is_public_url(bing_img, require_https=True):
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
    if not stripped.startswith(b"<") or _XML_UNSAFE_RE.search(stripped):
        raise ValueError("invalid or unsafe XML feed")
    root = ET.fromstring(stripped)
    if root.tag not in (
        "rss",
        "{http://www.w3.org/1999/02/22-rdf-syntax-ns#}RDF",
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
