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
_LIFE_IMPACT_RE = re.compile(
    terms(
        r"transit|transport|subway|metro|tube|underground|overground|rail|shinkansen|"
        r"bullet\s+train|commuter\s+train|(?:last|first)\s+trains?|"
        r"train\s+(?:services?|lines?|stations?|delays?|cancellations?|disrupt\w*|strikes?|crash\w*|schedules?|operators?|fares?|tickets?|commut\w*|networks?|derail\w*)|"
        r"bus(?:es)?|ferry|ferries|airport|flights?|highway|motorway|freeway|bridge|tunnel|"
        r"road\w*|lane\s+closure\w*|station\w*|commut\w*|traffic|TfL|MRT|BART|MTA|Sound\s+Transit|"
        r"(?<!air)(?<!air )(?<!US )(?<!U\.S\. )(?<!military )(?<!missile )(?<!drone )strikes?|walkout\w*|closure\w*|closed|shut(?:s|ting)?\s+down|disrupt\w*|delay\w*|"
        r"divert\w*|exit[- ]only|free\s+(?:transit|rides?)|extended\s+(?:service|hours)|"
        r"weather\s+(?:warning|alert|advisory|watch)|met\s+office|storm\w*|flood\w*|blizzard\w*|"
        r"snow\s+(?:alert|warning|storm|forecast)|ice\s+warning|freezing|heatwave|"
        r"extreme\s+(?:heat|cold)|wildfire\w*|bushfire\w*|typhoon|hurricane|cyclone|"
        r"earthquake\w*|tremor|landslide|air\s+quality\s+(?:alert|warning)|smog|"
        r"power\s+outage\w*|blackout\w*|water\s+(?:outage|main|shortage|boil|shutoff)|"
        r"gas\s+leak|utilit(?:y|ies)|outage\w*|heating\s+(?:outage|supply)|energy\s+bills?|"
        r"electricity\s+bills?|council|municipal\w*|mayor|city\s+hall|borough|"
        r"congestion\s+charge|ULEZ|property\s+tax|council\s+tax|rent\w*|housing|"
        r"cost\s+of\s+living|NHS|hospital\w*|clinic\w*|A&E|ambulance|school\s+closure\w*|"
        r"schools?\s+closed|firefighters?|blaze|evacuat\w*|public\s+safety|"
        r"health\s+(?:alert|advisory)|boil\s+water|parking\s+(?:ban|permit|fee)",
        r"地铁|轨交|轨道交通|公交|轻轨|高铁|铁路|火车|航班|机场|轮渡|高速|大桥|隧道|"
        r"道路|封路|封站|跳停|停运|延运|加开|限速|限行|交通管制|交通保障|通勤|拥堵|"
        r"罢工|停航|公交专用道|天气预警|气象预警|重要天气提示|寒潮|大风|暴雪|暴雨|强降雨|"
        r"台风|冰冻|结冰|降温|高温预警|热浪|雾霾|沙尘暴|地震|洪涝|内涝|山火|雷暴|"
        r"停电|停水|停气|断电|断水|供暖|供电|供水|燃气泄漏|水费|电费|燃气费|能源账单|"
        r"市政|市政府|区政府|居委会|社区|民生|医保|医院|急诊|诊所|停课|学校停课|中小学|"
        r"房租|租金|住房|公积金|保障房|物价|菜价|水电煤|火灾|消防|疏散|安全提示|公共服务|便民",
    ),
    re.IGNORECASE,
)
_LIFE_URGENT_RE = re.compile(
    terms(
        r"(?<!air)(?<!air )(?<!US )(?<!U\.S\. )(?<!military )(?<!missile )(?<!drone )strikes?|walkout\w*|closure\w*|shut(?:s|ting)?\s+down|outage\w*|blackout\w*|"
        r"flood\w*|storm\w*|blizzard\w*|warning|alert|advisory|evacuat\w*|blaze|exit[- ]only|"
        r"free\s+(?:transit|rides?)|extended\s+(?:service|hours)|road\s+closure\w*|lane\s+closure\w*",
        r"封站|封路|跳停|停运|延运|加开|限速|停电|停水|停气|寒潮|暴雪|暴雨|台风|冰冻|预警|重要天气提示|火灾|疏散|罢工|停课",
    ),
    re.IGNORECASE,
)
# Hard noise: geopolitics, isolated violent crime blotter, and forecast spam — always penalized.
_LIFE_HARD_NOISE_RE = re.compile(
    terms(
        r"airstrikes?|(?:US|U\.S\.|military|missile|drone)\s+strikes?|missile\w*|nuclear|sanctions|tariffs?|trade\s+war|foreign\s+policy|"
        r"diplomat\w*|UN\s+security\s+council|military\s+power|markets?\s+are\s+closed|"
        r"stock\s+market|consumer\s+subsidy|chipmaking\s+gear|export\s+curbs?|"
        r"stabbed|stabbing|shot\s+dead|murder\w*|homicide|manslaughter|"
        r"man\s+in\s+court|woman\s+in\s+court|jailed\s+(?:for|after)|sentenced\s+to|shoplift\w*|"
        r"arrested\s+(?:over|for|after)|tributes?\s+paid|fostered\s+more\s+than|"
        r"\d+[- ]day\s+weather\s+forecast|hourly\s+weather\s+forecast",
        r"军力报告|外交|制裁|关税|贸易战|导弹|空袭|股市|芯片禁令|"
        r"学术年会|研修班|联合培养|签约|携手|高质量发展|失而复得|送回手机|劝阻不文明行为|讨薪|法院判了",
    ),
    re.IGNORECASE,
)
# Soft event/entertainment/sports noise: penalized UNLESS an explicit resident disruption
# (e.g. "London road closures for World Cup final" / "London road closures for concert") is present.
_LIFE_NOISE_RE = re.compile(
    terms(
        r"celebrity|actor|actress|singer|honours?\s+list|new\s+year\s+honours|strictly|gromit|"
        r"MBE|OBE|CBE|theatre\s+shows?|movie\s+review|film\s+review|concert|album|box\s+office|"
        r"fashion|restaurant\s+review|bucket[- ]list|visit\s+to|attractions?\s+staying\s+open|"
        r"museums?\s+and\s+attractions|best\s+restaurants|kidulting|wrestling|NJPW|orange\s+cat|"
        r"football|soccer|basketball|baseball|hockey|striker|goalkeeper|midfielder|quarterback|"
        r"premier\s+league|NFL|NBA|MLB|NHL|NCAA|seahawks|practice\s+squad|player\s+grades|"
        r"touchdown|playoffs?|championship|world\s+cup|cricket\w*|rugby|tennis|match\s+report|"
        r"transfer\s+news|coach\s+fired|goals?\s+scored|win\s+over|defeats?",
        r"明星|演员|歌手|网红|综艺|演唱会|票房|影评|剧评|八卦|恋情|穿搭|打卡|旅游攻略|"
        r"跨年玩法|美食推荐|萌宠|搞笑|英超|中超|NBA|CBA|足球|篮球|网球|比赛结果|比分|"
        r"季后赛|夺冠|转会|球星",
    ),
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
    elif story["section"] == "life":
        signal(_LIFE_IMPACT_RE, 6, "local_resident_impact")
        urgent = signal(
            _LIFE_URGENT_RE, 2, "local_service_or_hazard_alert", title_only=True
        )
        signal(
            _LIFE_HARD_NOISE_RE,
            -10,
            "life_noise_or_non_resident_topic",
            title_only=True,
        )
        if not urgent:
            signal(
                _LIFE_NOISE_RE,
                -10,
                "life_noise_or_non_resident_topic",
                title_only=True,
            )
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
