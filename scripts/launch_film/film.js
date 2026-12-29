// The launch film, as a function of time: `seek(seconds)` draws the image of any moment.
//
// Images of homes come from film_shots.rs, those of the app from the app itself, and the cuts
// fall on the beats of score.py: 120 a minute, so a bar lasts two seconds.

const stage = document.getElementById("stage");
const FPS = 30;

const clamp = (x, a = 0, b = 1) => Math.min(b, Math.max(a, x));
const lerp = (a, b, u) => a + (b - a) * u;
const span = (t, a, b) => clamp((t - a) / (b - a));
const out = (u) => (u <= 0 ? 0 : u >= 1 ? 1 : 1 - 2 ** (-10 * u));
const soft = (u) => u * u * u * (u * (6 * u - 15) + 10);
const over = (u) => (u <= 0 ? 0 : u >= 1 ? 1 : 1 + 2.6 * (u - 1) ** 3 + 1.6 * (u - 1) ** 2);
/// 1 on each beat, then falling.
const pulse = (t, every = 0.5) => Math.exp(-((t % every) / every) * 5);
/// The same numbers every time: the film may be rendered in parts.
const chance = (seed) => {
    const x = Math.sin(seed * 127.1 + 311.7) * 43758.5453;
    return x - Math.floor(x);
};

const make = (tag, name, parent) => {
    const el = document.createElement(tag);
    if (name) el.className = name;
    parent?.append(el);
    return el;
};
const get = async (path) => (await fetch(path)).json();
const list = (folder) => get(`/list?of=${folder}`);

// -------------------------------------------------------------- pieces

/// Images still on their way when a moment is drawn.
let loading = [];
const show = (img, path) => {
    if (img.dataset.path === path) return;
    img.dataset.path = path;
    img.src = path;
    loading.push(img.decode().catch(() => console.log(`missing ${path}`)));
};

/// Words that rise from behind an edge, one after the other, and leave upwards. `*gold*`.
function type(parent, text, { at, until = 1e9, size = 150, x, y, name = "", stagger = 0.06 }) {
    const el = make("div", `type ${name}${x === undefined ? " center" : ""}`, parent);
    Object.assign(el.style, { fontSize: `${size}px`, top: `${y}px`, left: x === undefined ? "" : `${x}px` });
    const words = [];
    for (const [i, line] of text.split("\n").entries()) {
        if (i) make("br", "", el);
        for (const word of line.split(" ")) {
            const box = make("span", "word", el);
            const inner = make("span", word.startsWith("*") ? "gold" : "", box);
            inner.textContent = word.replaceAll("*", "");
            words.push(inner);
            el.append(" ");
        }
    }
    return (t) => {
        const seen = t >= at && t < until;
        el.style.visibility = seen ? "visible" : "hidden";
        if (!seen) return;
        words.forEach((word, i) => {
            const come = out((t - at - i * stagger) / 0.7);
            const go = soft(span(t, until - 0.32 + i * 0.012, until));
            word.style.transform = `translateY(${(1 - come) * 118 - go * 118}%) rotate(${(1 - come) * 5}deg)`;
        });
    };
}

/// A traced shot, from an image of it on.
function footage(parent, shot, kind, { at, first = 0, speed = 1, last = 1e9 }) {
    const img = make("img", "fill graded", parent);
    return (t) => {
        const i = clamp(Math.floor((t - at) * FPS * speed + 1e-6) + first, 0, last);
        show(img, `/work/shots/${shot}/${String(i).padStart(4, "0")}.${kind}`);
        return img;
    };
}

/// Pixel that shows a place of the home, for a camera of the engine.
function project(camera, size, [x, y, z]) {
    const [o, f, r, u] = [camera.origin, camera.forward, camera.right, camera.up];
    const dot = (a, b) => a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    const shift = dot(f, u);
    const axis = [0, 1, 2].map((k) => f[k] - u[k] * shift);
    const d = [x - o[0], y - o[1], z - o[2]];
    const depth = dot(d, axis);
    const sx = dot(d, r) / depth / r[3];
    const sy = (dot(d, u) / depth - shift) / u[3];
    return [((sx + 1) / 2) * 1920, ((1 - sy) / 2) * 1080, depth];
}

function night(parent) {
    const el = make("div", "fill", parent);
    el.style.background = "radial-gradient(1300px 900px at 50% 42%, #1b2b52 0%, #0d1530 48%, #05070d 100%)";
    return el;
}

function pill(parent, text, { at, until = 1e9, x, y }) {
    const el = make("div", "pill", parent);
    make("i", "", el);
    el.append(text);
    Object.assign(el.style, { left: `${x}px`, top: `${y}px` });
    return (t) => {
        const u = over(span(t, at, at + 0.4)) * (1 - soft(span(t, until - 0.25, until)));
        el.style.opacity = clamp(u * 1.5);
        el.style.transform = `translateY(${(1 - u) * 34}px) scale(${lerp(0.86, 1, u)})`;
        el.style.visibility = t >= at && t < until ? "visible" : "hidden";
    };
}

/// A window of the app, held in space. Places in it are in points of a window of 1440 by 900.
function appWindow(parent, width) {
    const height = (width * 900) / 1440;
    const box = make("div", "fill", parent);
    box.style.perspective = "2600px";
    const el = make("div", "window", box);
    const [left, top] = [(1920 - width) / 2, (1080 - height) / 2];
    Object.assign(el.style, { width: `${width}px`, height: `${height}px`, left: `${left}px`, top: `${top}px` });
    const img = make("img", "", el);
    const arrow = make("div", "", el);
    Object.assign(arrow.style, { position: "absolute", width: "2.1%", visibility: "hidden", filter: "drop-shadow(0 3px 5px #0006)", transformOrigin: "0 0" });
    arrow.innerHTML = '<svg viewBox="0 0 18 27" style="display:block"><path d="M1 1v20.5l4.9-4.6 3.3 7.9 3.6-1.5-3.3-7.7h6.9z" fill="#111" stroke="#fff" stroke-width="1.6" stroke-linejoin="round"/></svg>';
    /// Bring a place of the window to a place of the film.
    const aim = ([px, py], [sx, sy], { scale = 1, rx = 0, ry = 0, rz = 0, opacity = 1 } = {}) => {
        const at = [(px / 1440) * width, (py / 900) * height];
        el.style.transformOrigin = `${at[0]}px ${at[1]}px`;
        el.style.transform = `translate3d(${sx - left - at[0]}px, ${sy - top - at[1]}px, 0) rotateX(${rx}deg) rotateY(${ry}deg) rotateZ(${rz}deg) scale(${scale})`;
        el.style.opacity = opacity;
    };
    /// The pointer, and how far it is pressed.
    const point = (at, press = 0) => {
        arrow.style.visibility = at ? "visible" : "hidden";
        if (at) Object.assign(arrow.style, { left: `${at[0] / 14.4}%`, top: `${at[1] / 9}%`, transform: `scale(${1 - 0.18 * press})` });
    };
    return { el, img, aim, point };
}

/// Between keys `[time, value…]`, with a soft start and end.
function along(keys, t) {
    if (t <= keys[0][0]) return keys[0].slice(1);
    for (let i = 1; i < keys.length; i++) {
        const [a, b] = [keys[i - 1], keys[i]];
        if (t < b[0]) {
            const u = soft((t - a[0]) / (b[0] - a[0]));
            return a.slice(1).map((v, k) => lerp(v, b[k + 1], u));
        }
    }
    return keys.at(-1).slice(1);
}

// -------------------------------------------------------------- scenes

const scenes = [];
const scene = (from, to, build) => scenes.push({ from, to, build });

/// 0 – 12 s. A plan draws itself.
scene(0, 12, async (el) => {
    el.style.background = "#05070d";
    const { cameras, home, size } = await get("/work/shots/rise/home.json");
    const canvas = make("canvas", "fill", el);
    [canvas.width, canvas.height] = [1920, 1080];
    const pen = canvas.getContext("2d");
    const at = ([x, z]) => project(cameras[0], size, [x, 0.05, z]);
    // Every line of the drawing, wall after wall from the left.
    const lines = [];
    const add = (a, b, w, tone) => lines.push({ a, b, w, tone, x: Math.min(a[0], b[0]) });
    for (const wall of home.walls) {
        const [a, b] = [wall.start, wall.end];
        const long = Math.hypot(b[0] - a[0], b[1] - a[1]);
        const d = [(b[0] - a[0]) / long, (b[1] - a[1]) / long];
        const n = [-d[1] * wall.thickness / 2, d[0] * wall.thickness / 2];
        const on = (p) => (p[0] - a[0]) * d[0] + (p[1] - a[1]) * d[1];
        const holes = wall.openings.map((o) => [on(o.start), on(o.end)].sort((p, q) => p - q)).sort((p, q) => p[0] - q[0]);
        const where = (s, side) => [a[0] + d[0] * s + n[0] * side, a[1] + d[1] * s + n[1] * side];
        let from = 0;
        for (const [s, e] of [...holes, [long, long]]) {
            for (const side of [-1, 1]) add(where(from, side), where(s, side), 2.2, 1);
            add(where(s, -1), where(s, 1), 2.2, 1);
            if (e > s) add(where(e, -1), where(e, 1), 2.2, 1);
            from = e;
        }
        for (const o of wall.openings) {
            if (o.kind === "glazing") add(o.start, o.end, 1.2, 0.8);
            else if (o.kind !== "passage") {
                const wide = Math.hypot(o.end[0] - o.start[0], o.end[1] - o.start[1]);
                const closed = Math.hypot(o.hinge[0] - o.start[0], o.hinge[1] - o.start[1]) < 0.3 ? o.end : o.start;
                const base = Math.atan2(closed[1] - o.hinge[1], closed[0] - o.hinge[0]);
                const goal = Math.atan2(o.swing[1], o.swing[0]);
                const turn = Math.atan2(Math.sin(goal - base), Math.cos(goal - base));
                let last = closed;
                for (let k = 1; k <= 10; k++) {
                    const angle = base + (turn * k) / 10;
                    const next = [o.hinge[0] + Math.cos(angle) * wide, o.hinge[1] + Math.sin(angle) * wide];
                    add(last, next, 1.1, 0.6);
                    last = next;
                }
                add(o.hinge, last, 1.6, 0.8);
            }
        }
    }
    lines.sort((p, q) => p.x - q.x);
    const words = [
        type(el, "This is a floor plan.", { at: 0.75, until: 3.75, y: 455, size: 170 }),
        type(el, "Buyers see lines.", { at: 4, until: 7.25, y: 455, size: 170 }),
        type(el, "They should see *home.*", { at: 7.5, until: 11.5, y: 455, size: 170 }),
    ];
    return (t) => {
        pen.clearRect(0, 0, 1920, 1080);
        const push = 1 + 0.10 * soft(t / 12);
        pen.save();
        pen.translate(960, 540);
        // It ends exactly where the first image of the next shot shows the same walls.
        pen.scale(push / 1.10, push / 1.10);
        pen.translate(-960, -540);
        const still = t >= 11.5;
        const alpha = still ? 1 : lerp(0.8, 0.5, span(t, 0.5, 1.5)) + 0.25 * span(t, 9.5, 11.4);
        lines.forEach((line, i) => {
            const start = (i / lines.length) * 7.6;
            const u = out((t - start) / 0.8);
            if (u <= 0) return;
            const [p, q] = [at(line.a), at(line.b)];
            pen.strokeStyle = `rgba(246, 243, 236, ${alpha * line.tone})`;
            pen.lineWidth = line.w * (still ? 1.35 : 1);
            pen.beginPath();
            pen.moveTo(p[0], p[1]);
            pen.lineTo(lerp(p[0], q[0], u), lerp(p[1], q[1], u));
            pen.stroke();
            const tip = t - start;
            if (tip > 0 && tip < 0.35 && !still) {
                pen.fillStyle = `rgba(255, 207, 116, ${1 - tip / 0.35})`;
                pen.beginPath();
                pen.arc(lerp(p[0], q[0], u), lerp(p[1], q[1], u), 3.2, 0, 7);
                pen.fill();
            }
        });
        pen.restore();
        words.forEach((w) => w(t));
    };
});

/// 12 – 20 s. The walls rise from it.
scene(12, 20, async (el) => {
    const back = night(el);
    const shot = footage(el, "rise", "png", { at: 12, last: 239 });
    const deep = make("div", "shade deep", el);
    const flash = make("div", "fill", el);
    flash.style.background = "#fff4dc";
    const words = [
        type(el, "Meet", { at: 14, until: 15.9, x: 110, y: 760, size: 90, name: "small" }),
        type(el, "Lumen.", { at: 14.15, until: 15.9, x: 100, y: 820, size: 210 }),
        type(el, "From floor plan\nto *home.*", { at: 16, until: 19.8, x: 100, y: 740, size: 150 }),
    ];
    return (t) => {
        const img = shot(t);
        const hit = Math.exp(-(t - 12) * 5);
        img.style.transform = `scale(${1 + 0.05 * hit})`;
        flash.style.opacity = 0.55 * Math.exp(-(t - 12) * 9);
        back.style.opacity = span(t, 12, 13);
        deep.style.opacity = 0.92 * soft(span(t, 13.5, 14.2));
        words.forEach((w) => w(t));
    };
});

/// 20 – 32 s. Rooms, on the beat.
scene(20, 32, async (el) => {
    const cuts = [
        ["room-a", 20, 1.5], ["room-b", 21.5, 1.5], ["room-c", 23, 1], ["room-d", 24, 1.5], ["room-e", 25.5, 1.5],
        ["room-f", 27, 1], ["room-g", 28, 4],
    ];
    const shots = cuts.map(([name, at, long]) => {
        const box = make("div", "fill", el);
        return { box, at, long, draw: footage(box, name, "jpg", { at, last: Math.round(long * FPS) - 1 }) };
    });
    make("div", "shade", el);
    const say = (text, at, until) => type(el, text, { at, until, x: 100, y: 800, size: 190, stagger: 0.09 });
    const words = [
        say("Real light.", 20, 21.5), say("Real materials.", 21.5, 23), say("Real furniture.", 23, 25.5), say("Real rooms.", 25.5, 28),
        type(el, "Every room in this film", { at: 28.5, until: 31.8, x: 100, y: 800, size: 96 }),
        type(el, "is rendered by *Lumen.*", { at: 28.9, until: 31.8, x: 100, y: 900, size: 96 }),
    ];
    return (t) => {
        for (const { box, at, long, draw } of shots) {
            const on = t >= at && t < at + long;
            box.style.display = on ? "block" : "none";
            if (on) draw(t).style.transform = `scale(${1.015 + 0.085 * Math.exp(-(t - at) * 7)})`;
        }
        words.forEach((w) => w(t));
    };
});

/// 32 – 48 s. A plan goes into the app.
scene(32, 48, async (el) => {
    night(el);
    const win = appWindow(el, 1500);
    const sheet = make("div", "window", el);
    Object.assign(sheet.style, { width: "760px", height: "499px", left: "580px", top: "320px", background: "#fff", borderRadius: "10px" });
    show(make("img", "", sheet), "/work/app/plan.png");
    const veil = make("div", "fill", el);
    veil.style.background = "linear-gradient(90deg, #070c1cf2 0%, #070c1cd0 30%, #070c1c00 52%)";
    const words = [
        type(el, "Drop in a *plan.*", { at: 32, until: 35.4, y: 90, size: 180 }),
        type(el, "A photo. A scan. A PDF.", { at: 33, until: 35.4, y: 910, size: 72, name: "small dim" }),
        type(el, "Every area\nmeasured.", { at: 41.5, until: 42.9, x: 90, y: 410, size: 122 }),
        type(el, "Then *checked.*", { at: 43, until: 44.4, x: 90, y: 465, size: 122 }),
        type(el, "Read in *seconds.*", { at: 44.6, until: 47.8, y: 440, size: 200 }),
    ];
    const pills = ["14 windows", "9 doors", "10 rooms", "To scale"].map((text, i) => pill(el, text, { at: 38.5 + i * 0.5, until: 41.4, x: 90, y: 330 + i * 116 }));
    const flash = make("div", "fill", el);
    flash.style.background = "#fff";
    return (t) => {
        const come = over(span(t, 32.2, 32.9)), drop = soft(span(t, 35.1, 35.9));
        sheet.style.transform = `translateY(${lerp(900, 0, come) + drop * 40}px) rotate(${lerp(-14, -4, come) + 4 * drop + 1.2 * Math.sin(t * 1.6)}deg) scale(${lerp(1, 0.3, drop)})`;
        sheet.style.opacity = 1 - span(t, 35.75, 35.95);
        const open = out(span(t, 35.2, 36.4));
        // The whole window, its plan, the table of areas, then everything behind the words.
        const [px, py, sx, sy, scale, ry] = along([
            [37.4, 720, 450, 960, 540, 1, 0], [38.3, 560, 450, 1090, 545, 1.0, -7], [41.2, 560, 450, 1080, 540, 1.04, -4],
            [41.9, 1275, 470, 1420, 560, 2.3, -5], [44.2, 1275, 470, 1400, 540, 2.4, -2], [45, 720, 450, 960, 540, 1.02, 0], [48, 720, 450, 960, 540, 1.08, 0],
        ], t);
        const behind = soft(span(t, 44.2, 44.9));
        win.aim([px, py], [sx, sy + lerp(1000, 0, open)], { scale, ry, rx: lerp(40, 3, open), opacity: span(t, 35.2, 35.5) * (1 - 0.8 * behind) });
        win.el.style.filter = `blur(${behind * 7}px)`;
        const wait = 1 + (Math.floor(t * 12) % 6);
        show(win.img, `/work/app/import/${t < 36.4 ? "00" : t < 38 ? `0${wait}` : "10"}.png`);
        veil.style.opacity = soft(span(t, 41.2, 41.8)) * (1 - behind);
        flash.style.opacity = t < 38 ? 0 : 0.5 * Math.exp(-(t - 38) * 9);
        pills.forEach((p) => p(t));
        words.forEach((w) => w(t));
    };
});

/// 48 – 64 s. The home furnishes itself.
scene(48, 64, async (el) => {
    night(el);
    const { cameras, home, size } = await get("/work/shots/full/home.json");
    const world = make("div", "fill", el);
    const empty = make("img", "fill", world);
    const whole = make("img", "fill", world);
    const [lamp, sofa] = [["lamp", "pendant", "ceiling"], ["sofa", "bed", "table", "island", "knoxhult"]];
    const rank = (m) => (sofa.some((w) => m.includes(w)) ? 0 : lamp.some((w) => m.includes(w)) ? 2 : 1);
    const middle = home.furniture.filter((p) => p.level === 0 && p.size[0] * p.size[1] > 0.02);
    const order = middle.map((p, i) => ({ p, key: rank(p.model) + p.center[0] / 40 + chance(i) * 0.3 })).sort((a, b) => a.key - b.key);
    const pieces = order.map(({ p }, i) => {
        const [w, d, h] = p.size.map((s, k) => (k < 2 ? s / 2 + 0.05 : Math.min(s, 2.2)));
        const [c, s] = [Math.cos((p.yaw * Math.PI) / 180), Math.sin((p.yaw * Math.PI) / 180)];
        const corners = [];
        for (const y of [0, h]) for (const [a, b] of [[-w, -d], [w, -d], [w, d], [-w, d]]) corners.push(project(cameras[0], size, [p.center[0] + a * c + b * s, y, p.center[1] - a * s + b * c]));
        const img = make("img", "fill", world);
        img.style.clipPath = `polygon(${hull(corners).map(([x, y]) => `${x}px ${y}px`)})`;
        const x = corners.reduce((sum, q) => sum + q[0], 0) / 8, y = corners.reduce((sum, q) => sum + q[1], 0) / 8;
        img.style.transformOrigin = `${x}px ${y}px`;
        // Eight strokes a bar, closer and closer.
        const u = i / order.length;
        return { img, corners, at: 51 + 8 * (1 - (1 - u) ** 1.35) };
    });
    const canvas = make("canvas", "fill", world);
    [canvas.width, canvas.height] = [1920, 1080];
    const pen = canvas.getContext("2d");
    const total = home.arranged.reduce((sum, room) => sum + room.places, 0);
    const words = [
        type(el, "It furnishes itself.", { at: 48, until: 50.9, y: 455, size: 180 }),
        type(el, "Every passage measured.", { at: 60.1, until: 61.8, y: 470, size: 140 }),
        type(el, "Every door *clear.*", { at: 61.9, until: 63.5, y: 470, size: 140 }),
    ];
    const deep = make("div", "shade deep", el);
    const count = make("div", "type", el);
    Object.assign(count.style, { left: "90px", top: "836px", fontSize: "150px", fontVariantNumeric: "tabular-nums" });
    const under = make("div", "type small dim", el);
    Object.assign(under.style, { left: "98px", top: "984px", fontSize: "42px" });
    under.textContent = "placements tried for this home";
    return (t) => {
        show(empty, "/work/shots/bare/0000.png");
        show(whole, "/work/shots/full/0000.png");
        const dark = 1 - 0.62 * (1 - span(t, 50.6, 51.1)) - 0.62 * span(t, 59.8, 60.2);
        world.style.filter = `brightness(${dark})`;
        world.style.transform = `scale(${1.0 + 0.05 * soft(span(t, 48, 64)) + 0.006 * pulse(t)})`;
        whole.style.opacity = span(t, 59.2, 59.7);
        pen.clearRect(0, 0, 1920, 1080);
        for (const [i, piece] of pieces.entries()) {
            const u = over(span(t, piece.at, piece.at + 0.32));
            show(piece.img, "/work/shots/full/0000.png");
            piece.img.style.visibility = t >= piece.at && t < 59.8 ? "visible" : "hidden";
            piece.img.style.opacity = clamp(u * 2);
            piece.img.style.transform = `translateY(${(1 - u) * -46}px) scale(${lerp(1.22, 1, u)})`;
            // Places tried before the good one.
            const before = piece.at - t;
            if (before > 0 && before < 0.42) {
                for (let k = 0; k < 3; k++) {
                    const seed = i * 31 + k * 7 + Math.floor(t * 20);
                    const [dx, dy] = [(chance(seed) - 0.5) * 420, (chance(seed + 3) - 0.5) * 300];
                    trace(pen, piece.corners.slice(0, 4), dx * before * 2.4, dy * before * 2.4, `rgba(255, 207, 116, ${0.75 - k * 0.2})`);
                }
            } else if (before <= 0 && before > -0.3) trace(pen, piece.corners.slice(0, 4), 0, 0, `rgba(255, 244, 220, ${1 + before / 0.3})`);
        }
        const seen = span(t, 51, 51.3) * (1 - span(t, 59.6, 59.9));
        count.style.opacity = seen;
        under.style.opacity = seen * 0.8;
        deep.style.opacity = seen * 0.85;
        count.textContent = Math.round(total * soft(span(t, 51, 59))).toLocaleString("en-US");
        words.forEach((w) => w(t));
    };
});

const trace = (pen, corners, dx, dy, tone) => {
    pen.strokeStyle = tone;
    pen.lineWidth = 2.5;
    pen.beginPath();
    corners.forEach(([x, y], i) => (i ? pen.lineTo(x + dx, y + dy) : pen.moveTo(x + dx, y + dy)));
    pen.closePath();
    pen.stroke();
};

function hull(points) {
    const sorted = [...points].sort((a, b) => a[0] - b[0] || a[1] - b[1]);
    const half = (list) => {
        const kept = [];
        for (const p of list) {
            while (kept.length > 1) {
                const [a, b] = kept.slice(-2);
                if ((b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0]) > 0) break;
                kept.pop();
            }
            kept.push(p);
        }
        return kept.slice(0, -1);
    };
    return [...half(sorted), ...half(sorted.reverse())];
}

/// 64 – 78 s. One room, every style.
const MOODS = [["lin", "Linen & celadon"], ["terre", "Sand & terracotta"], ["olive", "Olive & oak"], ["petrole", "Greige & petrol blue"], ["cacao", "Greige & cocoa"], ["blanc", "White & wood"], ["neutre", "Warm neutral"]];
scene(64, 78, async (el) => {
    const images = MOODS.map(([id]) => {
        const img = make("img", "fill graded", el);
        show(img, `/work/shots/mood-${id}/0000.jpg`);
        return img;
    });
    make("div", "shade", el);
    const label = make("div", "pill", el);
    Object.assign(label.style, { right: "90px", top: "80px" });
    make("i", "", label);
    const name = make("span", "", label);
    // A bar each, then a beat each.
    const cuts = [];
    for (let i = 0; i < 4; i++) cuts.push([64 + i * 2, i]);
    for (let i = 0; i < 12; i++) cuts.push([72 + i * 0.5, (4 + i) % 7]);
    const words = [
        type(el, "One home.", { at: 64, until: 67.9, x: 100, y: 800, size: 190 }),
        type(el, "Any style.", { at: 68, until: 71.9, x: 100, y: 800, size: 190 }),
        type(el, "Pick a *mood.*", { at: 72, until: 77.8, x: 100, y: 800, size: 190 }),
    ];
    return (t) => {
        const [since, now] = cuts.filter(([at]) => at <= t).at(-1);
        const zoom = 1 + 0.10 * ((t - 64) / 14) + 0.035 * Math.exp(-(t - since) * 9);
        images.forEach((img, i) => {
            img.style.display = i === now ? "block" : "none";
            img.style.transform = `scale(${zoom})`;
        });
        name.textContent = MOODS[now][1];
        words.forEach((w) => w(t));
    };
});

/// 78 – 94 s. Through the door, and up the stairs.
scene(78, 94, async (el) => {
    // Through a door, into a loft, up to its mezzanine.
    const ways = [["walk-a", 78, 119], ["walk-b", 82, 119], ["walk-c", 86, 125]].map(([name, at, last]) => {
        const box = make("div", "fill", el);
        return { box, at, draw: footage(box, name, "jpg", { at, last }) };
    });
    make("div", "shade", el);
    // Rooms of the same home in the app, on the beat.
    const views = await list("app/visit");
    const cuts = [90, 91, 91.5, 92, 92.5, 93].slice(0, views.length);
    const dark = night(el);
    const win = appWindow(el, 1500);
    const deep = make("div", "shade deep", el);
    const words = [
        type(el, "Then walk in.", { at: 78.5, until: 82, x: 100, y: 800, size: 190 }),
        type(el, "Room by room.", { at: 82.5, until: 86, x: 100, y: 800, size: 190 }),
        type(el, "Floor by *floor.*", { at: 86.5, until: 89.9, x: 100, y: 800, size: 190 }),
        type(el, "Walk it *yourself.*", { at: 90.5, until: 93.8, x: 100, y: 800, size: 190 }),
    ];
    return (t) => {
        const now = ways.findLastIndex(({ at }) => t >= at);
        ways.forEach(({ box, at, draw }, i) => {
            box.style.display = i === now ? "block" : "none";
            if (i === now) draw(t).style.transform = `scale(${1.01 + 0.06 * Math.exp(-(t - at) * 7)})`;
        });
        const u = out(span(t, 90, 91.2));
        deep.style.opacity = dark.style.opacity = span(t, 90, 90.15);
        win.aim([720, 450], [960, lerp(1500, 510, u)], { scale: lerp(1.15, 1, u) + 0.012 * (t - 90), rx: lerp(30, 5, u), ry: 4 - (t - 90) * 1.2, opacity: span(t, 90, 90.2) });
        if (views.length && t >= 90) show(win.img, `/work/app/visit/${views[cuts.filter((at) => at <= t).length - 1]}`);
        words.forEach((w) => w(t));
    };
});

/// 94 – 104 s. Changes by hand.
scene(94, 104, async (el) => {
    night(el);
    const win = appWindow(el, 1500);
    const photos = [1, 3, 2, 0].map((k) => {
        const img = make("img", "fill graded", el);
        show(img, `/work/shots/swap-${k}/0000.jpg`);
        return img;
    });
    make("div", "shade deep", el);
    const words = [
        type(el, "Move it.", { at: 94, until: 96.9, x: 100, y: 800, size: 190 }),
        type(el, "Swap it.", { at: 97, until: 99.9, x: 100, y: 800, size: 190 }),
        type(el, "Change your *mind.*", { at: 100, until: 103.7, x: 100, y: 800, size: 190 }),
    ];
    // What the app showed, one state after the other: an armchair on its way, sofas, and back.
    const armchair = (k) => [757 + 7 * clamp(k - 1, 0, 28), 356 - 3 * clamp(k - 1, 0, 28)];
    const state = (t) => {
        if (t < 94.5) return 0;
        if (t < 97) return 1 + Math.round(28 * soft(span(t, 94.8, 96.6)));
        if (t < 97.6) return 30;
        if (t < 100.5) return 33;
        if (t < 101) return 30;
        return 1 + Math.round(28 * (1 - soft(span(t, 101, 102.8))));
    };
    return (t) => {
        const u = out(span(t, 94, 95));
        const [px, py, scale, ry] = along([
            [94, 760, 340, 1.05, 6], [95, 850, 330, 1.35, 3], [96.8, 930, 330, 1.45, -2], [97.3, 1130, 330, 1.5, -5], [98, 1130, 330, 1.6, -6],
            [100, 860, 290, 1.26, 4], [104, 860, 285, 1.36, -2],
        ], t);
        const k = state(t);
        win.aim([px, py], [1000, 430 + lerp(900, 0, u)], { scale, ry, rx: lerp(34, 6, u) });
        show(win.img, `/work/app/edit/${String(k).padStart(3, "0")}.png`);
        const near = (a, long = 0.18) => clamp(1 - Math.abs(t - a) / long);
        const hand = t < 96.7 ? along([[94.1, 640, 560, 0], [94.5, ...armchair(1), 1]], t).slice(0, 2)
            : along([[96.7, ...armchair(29)], [97, 878, 466], [97.55, 1385, 330]], t);
        if (t >= 94.5 && t < 96.7) hand.splice(0, 2, ...armchair(k));
        win.point(t < 100 ? hand : along([[100, 1300, 200], [100.5, 1174, 28]], t), Math.max(t > 94.45 && t < 96.65 ? 1 : 0, near(97), near(97.6), t > 100.5 ? pulse(t, 0.25) : 0));
        const now = t < 98 || t >= 100 ? -1 : Math.floor((t - 98) * 2);
        photos.forEach((img, i) => {
            img.style.display = i === now ? "block" : "none";
            img.style.transform = `scale(${1.02 + 0.03 * (t - 98) + 0.05 * Math.exp(-((t - 98) % 0.5) * 9)})`;
        });
        words.forEach((w) => w(t));
    };
});

/// 104 – 112 s. The whole catalogue.
scene(104, 112, async (el) => {
    el.style.background = "#05070d";
    const names = (await list("covers")).filter((n) => n.endsWith(".jpg"));
    const [columns, wide, high, gap] = [6, 480, 320, 22];
    const wall = make("div", "fill", el);
    const cards = names.map((name, i) => {
        const card = make("div", "card", wall);
        const img = make("img", "", card);
        show(img, `/work/covers/${name}`);
        const [cx, cy] = [i % columns, Math.floor(i / columns)];
        const [x, y] = [(cx - (columns - 1) / 2) * (wide + gap), (cy - 2.5) * (high + gap)];
        Object.assign(card.style, { width: `${wide}px`, height: `${high}px`, left: `${960 - wide / 2 + x}px`, top: `${540 - high / 2 + y}px` });
        return { card, x, y, far: Math.hypot(x, y) };
    });
    const dark = make("div", "fill", el);
    dark.style.background = "radial-gradient(1000px 420px at 50% 50%, #05070df0 0%, #05070db0 55%, #05070d30 100%)";
    const words = [
        type(el, "36 homes, ready.", { at: 105.5, until: 108.4, y: 440, size: 190 }),
        type(el, "Or bring *yours.*", { at: 108.5, until: 111.8, y: 440, size: 190 }),
    ];
    return (t) => {
        const u = soft(span(t, 104, 106.4));
        const scale = lerp(4.0, 0.80, u) * (1 - 0.012 * (t - 104));
        wall.style.transform = `perspective(2000px) rotateX(${lerp(0, 16, u)}deg) rotateZ(${lerp(0, -7, u)}deg) scale(${scale}) translate(${lerp(251, 0, u)}px, ${lerp(171, 40 - (t - 106) * 14, u)}px)`;
        cards.forEach(({ card, far }) => {
            const lit = Math.exp(-(((t - 104.4) * 900 - far) ** 2) / 60000);
            card.style.filter = `brightness(${1 + 0.5 * lit})`;
        });
        dark.style.opacity = span(t, 105.2, 105.8);
        words.forEach((w) => w(t));
    };
});

/// 112 – 120 s. The name.
scene(112, 120, async (el) => {
    const shot = footage(el, "last", "jpg", { at: 112, last: 134 });
    const dark = make("div", "fill", el);
    const words = [type(el, "See the home\nbefore it’s *built.*", { at: 112.4, until: 115.9, x: 100, y: 690, size: 170 })];
    const end = make("div", "fill", el);
    end.style.background = "radial-gradient(1200px 800px at 50% 45%, #1b2b52 0%, #0a1024 55%, #05070d 100%)";
    const icon = make("img", "", end);
    Object.assign(icon.style, { position: "absolute", width: "300px", left: "810px", top: "230px" });
    const last = [
        type(end, "Lumen", { at: 116.3, y: 540, size: 200 }),
        type(end, "From floor plan to home. On your Mac.", { at: 116.9, y: 780, size: 46, name: "small dim", stagger: 0.03 }),
    ];
    return (t) => {
        shot(t).style.transform = `scale(${1.02 + 0.05 * Math.exp(-(t - 112) * 5)})`;
        dark.style.background = "linear-gradient(0deg, #04060cd8 0%, #04060c40 45%, #04060c00 70%)";
        words.forEach((w) => w(t));
        end.style.opacity = soft(span(t, 115.8, 116.3)) * (1 - soft(span(t, 119.3, 119.95)));
        el.style.background = "#000";
        shot(t).style.opacity = 1 - span(t, 116.2, 116.4);
        dark.style.opacity = 1 - span(t, 116.2, 116.4);
        show(icon, "/work/app/icon.png");
        const u = over(span(t, 116, 116.6));
        icon.style.transform = `scale(${lerp(0.6, 1, u)})`;
        icon.style.opacity = clamp(u * 1.4);
        last.forEach((w) => w(t));
    };
});

// -------------------------------------------------------------- the film

const built = new Map();
async function open(s) {
    if (!built.has(s)) {
        const el = make("div", "scene", stage);
        built.set(s, { el, draw: await s.build(el) });
    }
    return built.get(s);
}

window.seek = async (t) => {
    loading = [];
    for (const s of scenes) {
        const on = t >= s.from && t < s.to;
        if (!on) {
            if (built.has(s)) built.get(s).el.style.display = "none";
            continue;
        }
        const { el, draw } = await open(s);
        el.style.display = "block";
        await draw(t);
    }
    await Promise.all(loading);
    // The image is captured once this one is on the page.
    await new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done)));
};
await document.fonts.ready;
window.ready = true;
