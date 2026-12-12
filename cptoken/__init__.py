import base64
from dataclasses import asdict, dataclass, field
import logging
import random
import time
from typing import TypedDict

try:
    from loguru import logger
except ImportError:  # pragma: no cover - test/runtime fallback
    logger = logging.getLogger(__name__)


def generate_ctoken(
    m1: int = -1,
    touchend: int = -1,
    m2: int = -1,
    visibilitychange: int = -1,
    m3: int = -1,
    m4: int = -1,
    openWindow: int = -1,
    m5: int = -1,
    timer: int = -1,
    timediff: float = 0,
    m6: int = -1,
    m7: int = -1,
    m8: int = -1,
    m9: int = -1,
    beforeunload: int = -1,
    ticket_collection_t: int = 0,
) -> str:
    _ = ticket_collection_t

    if touchend == -1:
        touchend = random.randint(30, 50)
    if visibilitychange == -1:
        visibilitychange = random.randint(10, 50)
    if beforeunload == -1:
        beforeunload = openWindow if openWindow != -1 else random.randint(10, 50)
    if timer == -1:
        timer = random.randint(1, 10)

    buf = bytearray(32)
    buf[0] = m1 if 0 <= m1 <= 255 else 255
    buf[2] = touchend if 0 <= touchend <= 255 else 255
    buf[4] = m2 if 0 <= m2 <= 255 else 255
    buf[6] = visibilitychange if 0 <= visibilitychange <= 255 else 255
    buf[8] = m3 if 0 <= m3 <= 255 else 255
    buf[10] = m4 if 0 <= m4 <= 255 else 255
    buf[12] = beforeunload if 0 <= beforeunload <= 255 else 255
    buf[14] = m5 if 0 <= m5 <= 255 else 255

    timer_int = int(timer)
    if 0 <= timer_int <= 65535:
        buf[16] = (timer_int >> 8) & 0xFF
        buf[18] = timer_int & 0xFF
    else:
        buf[16] = 255
        buf[18] = 255

    timediff_int = int(float(timediff))
    if 0 <= timediff_int <= 65535:
        buf[20] = (timediff_int >> 8) & 0xFF
        buf[22] = timediff_int & 0xFF
    else:
        buf[20] = 255
        buf[22] = 255

    buf[24] = m6 if 0 <= m6 <= 255 else 255
    buf[26] = m7 if 0 <= m7 <= 255 else 255
    buf[28] = m8 if 0 <= m8 <= 255 else 255
    buf[30] = m9 if 0 <= m9 <= 255 else 255
    return base64.b64encode(buf).decode("ascii")


@dataclass(slots=True)
class CTokenSnapshot:
    m1: int
    touchend: int
    m2: int
    visibilitychange: int
    m3: int
    m4: int
    openWindow: int
    m5: int
    timer: int
    timediff: float
    m6: int
    m7: int
    m8: int
    m9: int
    beforeunload: int = -1
    ticket_collection_t: int = 0
    base_timer: int = 0

    def to_dict(self) -> dict[str, int | float]:
        return asdict(self)

    def kwargs(self) -> dict[str, int | float]:
        return {
            "m1": self.m1,
            "touchend": self.touchend,
            "m2": self.m2,
            "visibilitychange": self.visibilitychange,
            "m3": self.m3,
            "m4": self.m4,
            "openWindow": self.openWindow,
            "m5": self.m5,
            "timer": self.timer,
            "timediff": self.timediff,
            "m6": self.m6,
            "m7": self.m7,
            "m8": self.m8,
            "m9": self.m9,
            "beforeunload": self.beforeunload,
        }

    def generate_ctoken(self) -> str:
        return self.generate_prepare_ctoken()

    def generate_prepare_ctoken(self) -> str:
        return generate_ctoken(**self.kwargs())

    def generate_create_ctoken(self) -> str:
        fields = self.kwargs()
        fields.pop("openWindow", None)
        fields.pop("beforeunload", None)
        return generate_ctoken(**fields)


class BrowserWindowState(TypedDict):
    scrollX: int
    scrollY: int
    innerWidth: int
    innerHeight: int
    outerWidth: int
    outerHeight: int
    screenX: int
    screenY: int
    screenWidth: int
    screenHeight: int
    screenAvailWidth: int
    screenAvailHeight: int


def generate_browser_window_state(
    *,
    screen_width: int | None = None,
    screen_height: int | None = None,
    maximized: bool | None = None,
    scroll: bool = False,
) -> BrowserWindowState:
    common_screens = [
        (1920, 1080),
        (2560, 1440),
        (1366, 768),
        (1440, 900),
        (1536, 864),
        (1600, 900),
        (1280, 720),
    ]

    if screen_width is None or screen_height is None:
        screen_width, screen_height = random.choice(common_screens)

    taskbar_height = random.choice([40, 48, 56, 64])
    screen_avail_width = screen_width
    screen_avail_height = screen_height - taskbar_height

    if maximized is None:
        maximized = random.random() < 0.65

    chrome_width_delta = random.choice([0, 8, 12, 16])
    chrome_height_delta = random.choice([80, 88, 96, 104, 112, 120])

    if maximized:
        outer_width = screen_avail_width
        outer_height = screen_avail_height
        screen_x = 0
        screen_y = 0
        inner_width = outer_width - chrome_width_delta
        inner_height = outer_height - chrome_height_delta
    else:
        outer_width = random.randint(
            int(screen_avail_width * 0.60),
            int(screen_avail_width * 0.90),
        )
        outer_height = random.randint(
            int(screen_avail_height * 0.60),
            int(screen_avail_height * 0.90),
        )
        max_x = max(0, screen_avail_width - outer_width)
        max_y = max(0, screen_avail_height - outer_height)
        screen_x = random.randint(0, max_x)
        screen_y = random.randint(0, max_y)
        inner_width = outer_width - chrome_width_delta
        inner_height = outer_height - chrome_height_delta

    inner_width = max(320, inner_width)
    inner_height = max(240, inner_height)

    if scroll:
        scroll_x = random.choice([0, 0, 0, random.randint(1, 200)])
        scroll_y = random.choice([0, random.randint(50, 2000)])
    else:
        scroll_x = 0
        scroll_y = 0

    return {
        "scrollX": scroll_x,
        "scrollY": scroll_y,
        "innerWidth": inner_width,
        "innerHeight": inner_height,
        "outerWidth": outer_width,
        "outerHeight": outer_height,
        "screenX": screen_x,
        "screenY": screen_y,
        "screenWidth": screen_width,
        "screenHeight": screen_height,
        "screenAvailWidth": screen_avail_width,
        "screenAvailHeight": screen_avail_height,
    }


@dataclass(slots=True)
class CTokenRuntimeState:
    m1: int
    touchend: int
    m2: int
    visibilitychange: int
    m3: int
    m4: int
    openWindow: int
    m5: int
    m6: int
    m7: int
    m8: int
    m9: int
    beforeunload: int = field(default_factory=lambda: random.randint(1, 3))
    ticket_collection_t: int = 0
    base_timer: int = field(default_factory=lambda: random.randint(10, 100))
    base_timediff: float = 0
    created_at_ms: int = field(default_factory=lambda: int(time.time() * 1000))

    def snapshot(self, now_ms: int | None = None) -> CTokenSnapshot:
        if now_ms is None:
            now_ms = int(time.time() * 1000)
        elapsed_seconds = max(0.0, (now_ms - self.created_at_ms) / 1000)
        timediff = self.base_timediff
        if self.ticket_collection_t > 0:
            timediff += max(0.0, (now_ms - self.ticket_collection_t) / 1000)
        return CTokenSnapshot(
            m1=self.m1,
            touchend=self.touchend,
            m2=self.m2,
            visibilitychange=self.visibilitychange,
            m3=self.m3,
            m4=self.m4,
            openWindow=self.openWindow,
            m5=self.m5,
            timer=self.base_timer + int(elapsed_seconds),
            timediff=timediff,
            m6=self.m6,
            m7=self.m7,
            m8=self.m8,
            m9=self.m9,
            beforeunload=self.beforeunload,
            ticket_collection_t=self.ticket_collection_t,
            base_timer=self.base_timer,
        )

    def kwargs(self, now_ms: int | None = None) -> dict[str, int | float]:
        return self.snapshot(now_ms=now_ms).kwargs()


def normalize_browser_window_state(raw: dict | None) -> BrowserWindowState | None:
    if not isinstance(raw, dict):
        return None
    keys = (
        "scrollX", "scrollY", "innerWidth", "innerHeight", "outerWidth",
        "outerHeight", "screenX", "screenY", "screenWidth", "screenHeight",
        "screenAvailWidth",
    )
    try:
        values = {key: int(raw[key]) for key in keys}
    except (KeyError, TypeError, ValueError):
        return None
    return BrowserWindowState(**values)


def init_ctoken_state(
    browser_window_state: BrowserWindowState | None = None,
    history_length: int = random.randint(2, 10),
    user_agent_length: int = 140,
    href_length: int = 76,
    device_pixel_ratio: float = 4.0,
    ticket_collection_t: int = 0,
    touchend: int = 0,
    visibilitychange: int = 0,
) -> CTokenRuntimeState:
    if browser_window_state is None:
        browser_window_state = generate_browser_window_state()

    def derive_d(index: int) -> int:
        now_mod_256 = int(time.time() * 1000) % 256
        values = [
            browser_window_state["scrollX"],
            browser_window_state["scrollY"],
            browser_window_state["innerWidth"],
            browser_window_state["innerHeight"],
            browser_window_state["outerWidth"],
            browser_window_state["outerHeight"],
            browser_window_state["screenX"],
            browser_window_state["screenY"],
            browser_window_state["screenWidth"],
            browser_window_state["screenHeight"],
            browser_window_state["screenAvailWidth"],
            history_length,
            user_agent_length,
            href_length,
            round(10 * (device_pixel_ratio or 1)),
            now_mod_256,
        ]
        return (values[index % 16] + values[(3 * index) % 16] + 17 * index) & 255

    state = CTokenRuntimeState(
        m1=derive_d(1),
        touchend=max(0, min(255, int(touchend))),
        m2=derive_d(2),
        visibilitychange=max(0, min(255, int(visibilitychange))),
        m3=derive_d(3),
        m4=derive_d(4),
        openWindow=random.randint(1, 3),
        m5=derive_d(5),
        m6=derive_d(6),
        m7=derive_d(7),
        m8=derive_d(8),
        m9=derive_d(9),
        ticket_collection_t=ticket_collection_t,
        created_at_ms=ticket_collection_t or int(time.time() * 1000),
    )
    if hasattr(logger, 'opt'):
        logger.opt(lazy=True).debug('ctoken state initialized: {}', lambda: state.snapshot().to_dict())
    return state


def sim_ctoken_state(
    before_state: CTokenRuntimeState,
    now_ms: int | None = None,
) -> CTokenSnapshot:
    if now_ms is None:
        now_ms = int(time.time() * 1000)

    source = before_state.snapshot(now_ms=before_state.created_at_ms)
    ticket_collection_t = source.ticket_collection_t
    base_timer = source.base_timer or source.timer
    touchend_add = random.choice([0, 0, 1, 2])
    open_window_add = random.choices([0, 0, 1], weights=[60, 20, 20], k=1)[0]
    visibilitychange_add = random.choices([0, 0, 1], weights=[60, 20, 20], k=1)[0]

    snapshot = CTokenSnapshot(
        m1=source.m1,
        touchend=source.touchend + touchend_add,
        m2=source.m2,
        visibilitychange=source.visibilitychange + visibilitychange_add,
        m3=source.m3,
        m4=source.m4,
        openWindow=source.openWindow + open_window_add,
        m5=source.m5,
        timer=base_timer + int((now_ms - ticket_collection_t) / 1000),
        timediff=max(0.0, (now_ms - ticket_collection_t) / 1000),
        m6=source.m6,
        m7=source.m7,
        m8=source.m8,
        m9=source.m9,
        ticket_collection_t=ticket_collection_t,
        base_timer=base_timer,
    )
    return snapshot


__all__ = [
    "CTokenRuntimeState",
    "CTokenSnapshot",
    "generate_ctoken",
    "generate_browser_window_state",
    "init_ctoken_state",
    "normalize_browser_window_state",
    "sim_ctoken_state",
]
