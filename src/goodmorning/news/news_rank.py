"""Transparent importance proxies, not an objective measure of news importance.

Signals use headlines and short publisher feed excerpts. Coverage/engagement are
weak prominence signals, never independent verification. Political lean is unused.
"""

import re
from datetime import datetime
from urllib.parse import urlsplit

POLICY = "importance-first-v1"


def terms(english, chinese=""):
    """English words need ASCII boundaries: CJK characters count as word characters
    for \\b, so "发布AI模型" would otherwise never match. Chinese terms have no boundaries."""
    pattern = r"(?<![A-Za-z0-9])(?:" + english + r")(?![A-Za-z0-9])"
    return pattern + ("|" + chinese if chinese else "")


AI_PATTERN = re.compile(
    terms(
        r"AI|artificial intelligence|machine learning|deep learning|LLMs?|"
        r"large language models?|OpenAI|ChatGPT|Anthropic|Claude|DeepSeek|"
        r"GPT[-\s]?\d|generative|neural networks?|Gemini|Llama|Qwen|Mistral|Kimi|"
        r"AlphaFold|reasoning models?|speech recognition|open (?:weights? |source )?models?",
        r"人工智能|机器学习|深度学习|大模型|大语言模型|语言模型|生成式|神经网络|智能体|"
        r"推理模型|语音识别|开源模型|通义千问|文心一言|豆包|智谱|月之暗面",
    ),
    re.IGNORECASE,
)

_AI_RELEASED_RE = re.compile(
    terms(
        r"launch\w*|releas\w*|introduc\w*|unveil\w*|announc\w*|open[- ]sourc\w*",
        r"发布|推出|上线|开源|亮相",
    ),
    re.IGNORECASE,
)
_AI_TECHNICAL_RE = re.compile(
    terms(
        r"models?|agents?|APIs?|weights|reasoning|security|scans?|chips?|GPUs?|inference|ASR|speech|robot\w*",
        r"模型|智能体|芯片|算力|推理|语音|机器人",
    ),
    re.IGNORECASE,
)
_AI_RESEARCH_RE = re.compile(
    terms(
        r"research|benchmark\w*|reasoning|scientific|open weights|multimodal|clinical|drug discovery|protein|foundation model",
        r"研究|基准|多模态|科研|蛋白质|药物研发|基础模型",
    ),
    re.IGNORECASE,
)
_AI_SAFETY_RE = re.compile(
    terms(
        r"safety|security|vulnerabilit\w*|cyber\w*|breach\w*|hack\w*|steals?|stolen|sabotag\w*|leak\w*|alignment|misconduct|copyright|lawsuit|antitrust|regulat\w*|export controls?",
        r"安全|漏洞|网络攻击|数据泄露|泄露|黑客|窃取|破坏|对齐|版权|诉讼|反垄断|监管|出口管制",
    ),
    re.IGNORECASE,
)
_AI_INDUSTRY_RE = re.compile(
    terms(
        r"acquisit\w*|merger\w*|funding|funded|investment\w*|invests?|valuation|data[- ]centres?|data[- ]centers?|chip ban|compute infrastructure|public[- ]private|ipo|semiconductors?",
        r"收购|并购|融资|投资|估值|数据中心|芯片禁令|上市|半导体|公私合作",
    ),
    re.IGNORECASE,
)
_AI_ROUNDUP_RE = re.compile(
    terms(r"newsletter|round[- ]?up|the download|weekly digest", r"周报|速览|一周回顾"),
    re.IGNORECASE,
)
_AI_PROMO_RE = re.compile(
    terms(
        r"disrupt \d{4}|buy tickets|pass savings|prices rise|discount|sponsored|campaigns with|creative ideas into campaigns",
        r"优惠|折扣|限时|购票|赞助",
    ),
    re.IGNORECASE,
)
_AI_MARKETING_RE = re.compile(
    terms(r"turns? (?:days|creative ideas)|customer stor\w*|case stud\w*", r"客户案例"),
    re.IGNORECASE,
)
_AI_SHOW_HN_RE = re.compile(r"^show hn\b", re.IGNORECASE)
_MAJOR_CONFLICT_RE = re.compile(
    terms(
        r"(?<!trade )(?<!trade-)war|invasion|ceasefire|peace deal|missile\w*|airstrikes?|nuclear|hurricane|earthquake|wildfires?|storm\w*|flood\w*|snow\w*|blizzard\w*|fire\w*|blaze\w*|evacuat\w*|attack\w*|Ebola|pandemic|epidemic|outbreak|famine|mass casualties",
        r"(?<!贸易)战争|入侵|停火|和平协议|导弹|空袭|核武|核电|飓风|台风|地震|山火|风暴|暴雨|洪水|暴雪|火灾|撤离|袭击|埃博拉|疫情|饥荒|伤亡",
    ),
    re.IGNORECASE,
)
_MAJOR_PUBLIC_AFFAIRS_RE = re.compile(
    terms(
        r"elections?|by[- ]elections?|government|parliament|prime minister|president|supreme court|court\w*|international law|sanctions|tariffs?|trade war|budget|tax break|interest rates?|central bank|NHS|healthcare|hospital\w*|mental health review|legislation|national security|strike\w*|energy bills?|utility bills?|housing|workers?|diplomatic|consular|embassy|arrest\w*|espionage|intelligence|rail|transit",
        r"选举|大选|政府|国务院|议会|国会|人大|总理|总统|国家主席|最高法院|法院|国际法|制裁|关税|贸易战|预算|减税|利率|央行|医保|医疗|医院|立法|国家安全|罢工|能源账单|住房|外交|领事|使馆|逮捕|间谍|情报",
    ),
    re.IGNORECASE,
)
_SOCIAL_VIDEO_DOMAINS = frozenset(
    {
        "youtube.com",
        "youtu.be",
        "m.youtube.com",
        "twitter.com",
        "x.com",
        "mobile.twitter.com",
        "xcancel.com",
        "nitter.net",
        "reddit.com",
        "old.reddit.com",
        "tiktok.com",
        "instagram.com",
        "facebook.com",
        "threads.net",
        "imgur.com",
    }
)
CONTEXT_BONUS_CAP = 2
SUMMARY_SIGNAL_LIMIT = 240


def _hostname(url):
    try:
        return (urlsplit(url).hostname or "").lower().removeprefix("www.")
    except ValueError:
        return ""


_MAJOR_ENTERTAINMENT_RE = re.compile(
    terms(
        r"actor|singer|celebrity|prince harry|duke of sussex|memoir|last dancer|punk turns|football|premier league",
        r"明星|演员|歌手|网红|综艺|足球|英超",
    ),
    re.IGNORECASE,
)
_MAJOR_ISOLATED_RE = re.compile(
    terms(r"trespass|shoplift\w*|parking dispute|mother of.*worker|know the truth"),
    re.IGNORECASE,
)
_OPINION_RE = re.compile(
    r"^(?:opinion|comment|why\b)|\b(?:opinion:|editorial:)\b|^(?:评论|社评|社论|观点)[:：]",
    re.IGNORECASE,
)


def ai_relevance(story):
    """Conservative text signal, not factual verification or a feed-label shortcut."""
    if AI_PATTERN.search(story.get("title", "")):
        return True
    summary = story.get("summary", "")
    if summary and AI_PATTERN.search(summary):
        return True
    return any(
        (text := source.get("summary", "")) and AI_PATTERN.search(text)
        for source in story.get("sources", ())
    )


def source_genre(source):
    path = urlsplit(source["url"]).path.casefold()
    if "/opinion/" in path or "/commentisfree/" in path:
        return "opinion"
    if "/sport/" in path or "/sports/" in path:
        return "sport"
    if any(
        part in path
        for part in ("/books/", "/music/", "/film/", "/lifeandstyle/", "/fashion/")
    ):
        return "entertainment"
    return "news"


def importance(story):
    title = story["title"].casefold()
    relevant = story["section"] != "ai" or ai_relevance(story)
    # Trim each source excerpt to a concise leading snippet so verbose
    # multi-paragraph RSS descriptions do not outweigh 1-sentence feeds.
    summary = " ".join(
        s[:SUMMARY_SIGNAL_LIMIT]
        for source in story["sources"]
        if (s := source.get("summary", ""))
    )
    reasons, score, context_bonus = [], 0, 0

    def signal(pattern, weight, reason, title_only=False):
        nonlocal score, context_bonus
        if pattern.search(title):
            score += weight
            reasons.append(reason)
            return True
        if not title_only and summary and pattern.search(summary):
            if weight < 0:
                score += weight
                reasons.append(reason)
            else:
                bonus = min(weight, CONTEXT_BONUS_CAP - context_bonus)
                if bonus > 0:
                    score += bonus
                    context_bonus += bonus
                reasons.append("context_" + reason)
            return True
        return False

    if story["section"] == "ai":
        if _AI_RELEASED_RE.search(title) and (
            _AI_TECHNICAL_RE.search(title)
            or (summary and _AI_TECHNICAL_RE.search(summary))
        ):
            score += 6
            reasons.append("model_or_tool_release")
        signal(_AI_RESEARCH_RE, 5, "research_or_capability")
        signal(_AI_SAFETY_RE, 7, "safety_security_or_governance")
        signal(_AI_INDUSTRY_RE, 5, "industry_or_infrastructure")
        signal(
            _AI_ROUNDUP_RE, -8, "roundup_not_a_specific_development", title_only=True
        )
        signal(_AI_PROMO_RE, -12, "promotion", title_only=True)
        signal(_AI_MARKETING_RE, -10, "customer_marketing", title_only=True)
        signal(_AI_SHOW_HN_RE, -3, "self_promoted_project", title_only=True)
    else:
        signal(_MAJOR_CONFLICT_RE, 8, "conflict_disaster_or_public_health")
        signal(_MAJOR_PUBLIC_AFFAIRS_RE, 7, "public_affairs_or_economic_consequence")
        signal(
            _MAJOR_ENTERTAINMENT_RE,
            -10,
            "entertainment_or_personal_story",
            title_only=True,
        )
        signal(
            _MAJOR_ISOLATED_RE,
            -6,
            "isolated_incident_or_human_interest",
            title_only=True,
        )
    signal(_OPINION_RE, -2, "background_or_opinion", title_only=True)
    genres = {source_genre(source) for source in story["sources"]}
    genre = "news" if "news" in genres else sorted(genres)[0]
    if genre != "news":
        score -= 10
        reasons.append("publisher_" + genre + "_not_straight_news")
    coverage = min(max(story["outlets"] - 1, 0), 3)
    if coverage:
        score += coverage
        reasons.append("multiple_publisher_domains")
    priority = max(
        (source.get("priority", 0) for source in story["sources"]), default=0
    )
    score += priority
    if priority:
        reasons.append("configured_editorial_priority")
    points = max((source.get("points", 0) for source in story["sources"]), default=0)
    is_show_hn = bool(_AI_SHOW_HN_RE.search(title))
    if points >= 500 and not is_show_hn:
        score += 3
        reasons.append("high_discussion_interest_not_verification")
    elif points >= 200 and not is_show_hn:
        score += 2
        reasons.append("discussion_interest_not_verification")
    elif points >= 100:
        score += 1
        reasons.append("discussion_interest_not_verification")
    is_discovery_only = bool(story["sources"]) and all(
        source.get("via") == "hn" or source.get("role") == "discovery"
        for source in story["sources"]
    )
    if is_discovery_only:
        if all(
            _hostname(source.get("url", "")) in _SOCIAL_VIDEO_DOMAINS
            for source in story["sources"]
        ):
            score -= 3
            reasons.append("social_or_video_link_not_reporting")
        if any("points" in source for source in story["sources"]) and points < 50:
            score -= 2
            reasons.append("low_engagement_discovery_link")
    if story.get("date_basis", "published") != "published":
        score -= 2
        reasons.append("discovery_or_update_date_not_publication")
    if all(source.get("role") == "primary" for source in story["sources"]):
        if not any(
            reason in reasons
            for reason in (
                "model_or_tool_release",
                "research_or_capability",
                "safety_security_or_governance",
                "industry_or_infrastructure",
            )
        ):
            score -= 4
            reasons.append("first_party_without_substantive_signal")
        reasons.append("first_party_claims")
    if not relevant:
        reasons.append("no_explicit_ai_relevance_in_collected_text")
    return {
        "policy": POLICY,
        "score": score,
        "reasons": reasons or ["no_identified_impact_signal"],
        "eligible": relevant and score >= 5 and genre == "news",
        "genre": genre,
        **({"ai_relevant": relevant} if story["section"] == "ai" else {}),
    }


def rank_stories(stories):
    ranked = [{**story, "ranking": importance(story)} for story in stories]
    ranked.sort(
        key=lambda story: (
            story.get("period", story["date"]),
            story["section"],
            -story["ranking"]["score"],
            -max(
                datetime.fromisoformat(source["published"]).timestamp()
                for source in story["sources"]
            ),
            story["title"].casefold(),
        )
    )
    return ranked
