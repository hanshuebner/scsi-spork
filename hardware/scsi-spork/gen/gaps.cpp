// Closes the connections an autorouter leaves open. Reads the board's copper as text (route.py, gaps_export), searches
// paths on a 0.05 mm grid over F.Cu and B.Cu and may push aside plain signal tracks, which it then routes again.
// Input lines:  net id soft | seg id net layers soft x1 y1 x2 y2 r | pad id net layers n x y ... cx cy | edge x1 y1 x2 y2 r | keep n x y ...
// Output lines: cut id | track net layer x1 y1 x2 y2 | via net x y | open net
#include <algorithm>
#include <cmath>
#include <cstdio>
#include <cstring>
#include <map>
#include <queue>
#include <set>
#include <string>
#include <vector>
using namespace std;
const double G = 0.05, TRACK = 0.075, CLEAR = 0.132, VIA = 0.25, EDGE = 0.255, DRILL = 0.15;
const int W = 2040, H = 2940, N = W * H;
struct P { double x, y; };
struct Obj { int id, net, layers; bool soft, pad, live = true; vector<P> p; double r; P c; };  // a capsule (2 points) or a polygon
vector<Obj> obj;
map<int, bool> softnet;
static double dseg(P a, P b, P q) {
    double dx = b.x - a.x, dy = b.y - a.y, l = dx * dx + dy * dy, t = l ? max(0., min(1., ((q.x - a.x) * dx + (q.y - a.y) * dy) / l)) : 0;
    return hypot(a.x + t * dx - q.x, a.y + t * dy - q.y);
}
static double dist(const Obj& o, P q) {
    if (o.p.size() == 2) return dseg(o.p[0], o.p[1], q) - o.r;
    double d = 1e9; bool in = false; size_t n = o.p.size();
    for (size_t i = 0, k = n - 1; i < n; k = i++) {
        d = min(d, dseg(o.p[i], o.p[k], q));
        if ((o.p[i].y > q.y) != (o.p[k].y > q.y) && q.x < (o.p[k].x - o.p[i].x) * (q.y - o.p[i].y) / (o.p[k].y - o.p[i].y) + o.p[i].x) in = !in;
    }
    return in ? -d : d;
}
// Per layer and kind (track, via): who is in the way. 0 free, net id of the only one, -1 several soft nets, -2 never
vector<int> who[2][2];
vector<float> history;
static void mark(int& c, int net, bool hard) {
    if (hard && net <= 0) c = -2;
    else if (c == 0) c = hard ? net + 1000000 : net;
    else if (c == -2) return;
    else if (c <= -3) { if (hard && net != -3 - c) c = -2; }
    else {
        int cn = c > 1000000 ? c - 1000000 : c; bool ch = c > 1000000;
        if (cn == net) { if (hard) c = net + 1000000; return; }
        c = (hard || ch) ? ((hard && ch) ? -2 : (hard ? -3 - net : -3 - cn)) : -1;  // -3-n: hard of net n plus soft others
    }
}
static void raster(const Obj& o) {
    double x0 = 1e9, y0 = 1e9, x1 = -1e9, y1 = -1e9, m = o.r + VIA + max(CLEAR, EDGE) + G;
    for (P q : o.p) x0 = min(x0, q.x), y0 = min(y0, q.y), x1 = max(x1, q.x), y1 = max(y1, q.y);
    for (int k = max(0, int((y0 - m) / G)); k <= min(H - 1, int((y1 + m) / G)); k++)
        for (int i = max(0, int((x0 - m) / G)); i <= min(W - 1, int((x1 + m) / G)); i++) {
            double d = dist(o, {i * G, k * G}), c = o.net < 0 ? EDGE : CLEAR;
            for (int l = 0; l < 2; l++) if (o.layers >> l & 1) {
                if (d < TRACK + c) mark(who[l][0][k * W + i], o.net, !o.soft);
                if (d < VIA + c) { mark(who[0][1][k * W + i], o.net, !o.soft); }
            }
            if (o.pad && d < VIA + 0.01) who[1][1][k * W + i] = -2;  // no via in a pad, whoever it belongs to
            if (!o.pad && o.layers == 3 && o.net > 0 && dist(o, {i * G, k * G}) + o.r < 2 * DRILL + 0.21) who[1][1][k * W + i] = -2;  // hole to hole
        }
}
static void redraw() {
    for (auto& a : who) for (auto& v : a) v.assign(N, 0);
    for (auto& o : obj) if (o.live) raster(o);
}
static bool may(int c, int net, float& extra, float rip) {
    extra = 0;
    if (c == 0 || c == net || c == net + 1000000) return true;
    if (c == -2 || c > 1000000) return false;
    if (c <= -3) { if (-3 - c != net) return false; extra = 2 * rip; return true; }
    extra = c == -1 ? 2 * rip : rip; return true;
}
static bool touch(const Obj& a, const Obj& b) {
    if (!(a.layers & b.layers)) return false;
    if (a.pad && b.pad) { for (P q : a.p) if (dist(b, q) < 0) return true; for (P q : b.p) if (dist(a, q) < 0) return true; return false; }
    auto ends = [](const Obj& o) { return o.pad ? vector<P>{o.c} : o.p; };
    for (P q : ends(a)) if (dist(b, q) < 0.01) return true;
    for (P q : ends(b)) if (dist(a, q) < 0.01) return true;
    return false;
}
static vector<vector<int>> parts(int net) {
    vector<int> v; for (size_t i = 0; i < obj.size(); i++) if (obj[i].live && obj[i].net == net) v.push_back(i);
    vector<int> g(v.size()); for (size_t i = 0; i < v.size(); i++) g[i] = i;
    auto root = [&](int i) { while (g[i] != i) i = g[i] = g[g[i]]; return i; };
    for (size_t i = 0; i < v.size(); i++) for (size_t k = 0; k < i; k++) if (root(i) != root(k) && touch(obj[v[i]], obj[v[k]])) g[root(i)] = root(k);
    map<int, vector<int>> m; for (size_t i = 0; i < v.size(); i++) m[root(i)].push_back(v[i]);
    vector<vector<int>> r; for (auto& q : m) { bool pad = false; for (int i : q.second) pad |= obj[i].pad; if (pad) r.push_back(q.second); }
    return r;
}
static void cells(const vector<int>& part, vector<int>& out) {
    for (int i : part) { auto& o = obj[i];
        for (int l = 0; l < 2; l++) if (o.layers >> l & 1) {
            if (o.pad) { out.push_back(l * N + int(round(o.c.y / G)) * W + int(round(o.c.x / G))); continue; }
            double len = hypot(o.p[1].x - o.p[0].x, o.p[1].y - o.p[0].y); int n = max(1, int(len / G));
            for (int k = 0; k <= n; k++) { double t = double(k) / n;
                P q{o.p[0].x + t * (o.p[1].x - o.p[0].x), o.p[0].y + t * (o.p[1].y - o.p[0].y)};
                out.push_back(l * N + int(round(q.y / G)) * W + int(round(q.x / G))); }
        } }
}
int nextid = 10000000;
static bool route(int net, float rip, set<int>& disturbed) {
    auto ps = parts(net);
    while (ps.size() > 1) {
        vector<float> cost(2 * N, 1e18f); vector<int> from(2 * N, -2); vector<char> goal(2 * N, 0);
        size_t s = 0; for (size_t i = 0; i < ps.size(); i++) if (ps[i].size() < ps[s].size()) s = i;
        vector<int> a, b; cells(ps[s], a); for (size_t i = 0; i < ps.size(); i++) if (i != s) cells(ps[i], b);
        for (int c : b) goal[c] = 1;
        priority_queue<pair<float, int>, vector<pair<float, int>>, greater<pair<float, int>>> q;
        for (int c : a) if (cost[c] > 0) cost[c] = 0, from[c] = -1, q.push({0, c});
        int end = -1;
        while (!q.empty()) {
            auto [d, c] = q.top(); q.pop(); if (d > cost[c]) continue;
            if (goal[c]) { end = c; break; }
            int l = c / N, r = c % N, x = r % W, y = r / W; float e;
            for (int dy = -1; dy <= 1; dy++) for (int dx = -1; dx <= 1; dx++) if (dx || dy) {
                int u = x + dx, v = y + dy; if (u < 0 || v < 0 || u >= W || v >= H) continue;
                int t = v * W + u, f = l * N + t; if (!goal[f] && !may(who[l][0][t], net, e, rip)) continue; if (goal[f]) e = 0;
                float w = d + (dx && dy ? 1.4142f : 1.f) * (1 + e + history[f]);
                if (w < cost[f]) cost[f] = w, from[f] = c, q.push({w, f});
            }
            float e1, e2; if (who[1][1][r] != -2 && may(who[0][1][r], net, e1, rip)) { (void)e2;
                int f = (1 - l) * N + r; float w = d + 25 + e1 * 12;
                if (w < cost[f]) cost[f] = w, from[f] = c, q.push({w, f}); }
        }
        if (end < 0) return false;
        vector<int> path; for (int c = end; c >= 0; c = from[c]) path.push_back(c);
        vector<Obj> fresh;
        auto at = [](int c) { int r = c % N; return P{(r % W) * G, (r / W) * G}; };
        for (size_t i = 0; i + 1 < path.size();) {
            if (path[i] / N != path[i + 1] / N) { Obj o; o.id = nextid++; o.net = net; o.layers = 3; o.soft = true; o.pad = false; P q = at(path[i]); o.p = {q, q}; o.r = VIA; fresh.push_back(o); i++; continue; }
            size_t k = i + 1; int step = path[k] - path[i]; while (k + 1 < path.size() && path[k + 1] - path[k] == step) k++;
            Obj o; o.id = nextid++; o.net = net; o.layers = 1 << (path[i] / N); o.soft = true; o.pad = false; o.p = {at(path[i]), at(path[k])}; o.r = TRACK; fresh.push_back(o); i = k;
        }
        for (int c : path) for (int dy = -2; dy <= 2; dy++) for (int dx = -2; dx <= 2; dx++) { int f = c + dy * W + dx; if (f >= 0 && f < 2 * N) history[f] += 0.8f; }
        for (auto& o : obj) if (o.live && o.soft && o.net != net) {
            bool bad = false;
            for (auto& f : fresh) if (f.layers & o.layers) { double len = hypot(f.p[1].x - f.p[0].x, f.p[1].y - f.p[0].y); int n = max(1, int(len / 0.05));
                for (int k = 0; k <= n && !bad; k++) { double t = double(k) / n; if (dist(o, {f.p[0].x + t * (f.p[1].x - f.p[0].x), f.p[0].y + t * (f.p[1].y - f.p[0].y)}) < f.r + CLEAR - 0.004) bad = true; }
                if (bad) break; }
            if (bad) { o.live = false; disturbed.insert(o.net); }
        }
        for (auto& f : fresh) obj.push_back(f);
        redraw(); ps = parts(net);
    }
    return true;
}
// Loose ends left by cutting: soft tracks whose free end touches nothing
static void trim(int net) {
    for (bool again = true; again;) { again = false;
        for (auto& o : obj) if (o.live && o.soft && o.net == net && !o.pad) {
            auto held = [&](P q) { for (auto& t : obj) if (&t != &o && t.live && t.net == net && (t.layers & o.layers) && dist(t, q) < 0.01) return true; return false; };
            if (o.layers == 3) { int l = 0; for (int k = 0; k < 2; k++) for (auto& t : obj) if (&t != &o && t.live && t.net == net && (t.layers >> k & 1) && (dist(t, o.p[0]) < 0.01 || (!t.pad && (dist(o, t.p[0]) < 0.01 || dist(o, t.p[1]) < 0.01)))) { l++; break; }
                if (l < 2) o.live = false, again = true; }
            else if (!held(o.p[0]) || !held(o.p[1])) {
                // an end may lie under another track's end
                auto near = [&](P q) { for (auto& t : obj) if (&t != &o && t.live && t.net == net && (t.layers & o.layers) && !t.pad) for (P e : t.p) if (hypot(e.x - q.x, e.y - q.y) < o.r) return true; return false; };
                if ((!held(o.p[0]) && !near(o.p[0])) || (!held(o.p[1]) && !near(o.p[1]))) o.live = false, again = true; }
        } }
}
int main(int argc, char** argv) {
    FILE* f = fopen(argv[1], "r"); int rounds = atoi(argv[2]); char kind[16]; map<int, int> orig;
    while (fscanf(f, "%15s", kind) == 1) {
        Obj o; string k = kind; int soft = 0, n;
        if (k == "net") { int id; if (fscanf(f, "%d %d", &id, &soft) != 2) return 1; softnet[id] = soft; continue; }
        o.p.resize(2); o.pad = false; o.r = 0; o.id = -1; o.net = -1; o.layers = 3; o.soft = false;
        if (k == "seg") { if (fscanf(f, "%d %d %d %d %lf %lf %lf %lf %lf", &o.id, &o.net, &o.layers, &soft, &o.p[0].x, &o.p[0].y, &o.p[1].x, &o.p[1].y, &o.r) != 9) return 1; o.soft = soft; }
        else if (k == "edge") { if (fscanf(f, "%lf %lf %lf %lf %lf", &o.p[0].x, &o.p[0].y, &o.p[1].x, &o.p[1].y, &o.r) != 5) return 1; }
        else { if (k == "pad") { if (fscanf(f, "%d %d %d", &o.id, &o.net, &o.layers) != 3) return 1; o.pad = true; }
            if (fscanf(f, "%d", &n) != 1) return 1; o.p.resize(n); for (auto& q : o.p) if (fscanf(f, "%lf %lf", &q.x, &q.y) != 2) return 1;
            if (o.pad && fscanf(f, "%lf %lf", &o.c.x, &o.c.y) != 2) return 1; }
        obj.push_back(o);
    }
    if (rounds == 0) for (auto& s : softnet) if (s.second) { auto p = parts(s.first); if (p.size() > 1) { printf("net %d:", s.first); for (auto& q : p) { printf(" ["); for (int i : q) if (obj[i].pad) printf(" %.2f,%.2f", obj[i].c.x, obj[i].c.y); printf(" ]"); } puts(""); } }
    size_t given = obj.size(); history.assign(2 * N, 0); redraw();
    set<int> todo; for (auto& s : softnet) if (s.second && parts(s.first).size() > 1) todo.insert(s.first);
    for (int r = 0; r < rounds && !todo.empty(); r++) {
        fprintf(stderr, "round %d: %zu nets open:", r, todo.size()); for (int n : todo) fprintf(stderr, " %d", n); fprintf(stderr, "\n");
        set<int> next;
        for (int n : todo) { set<int> hurt; if (!route(n, 6.f + 3 * r, hurt)) next.insert(n); for (int h : hurt) { trim(h); next.insert(h); } redraw(); }
        todo.clear(); for (int n : next) if (parts(n).size() > 1) todo.insert(n);
    }
    for (size_t i = 0; i < obj.size(); i++) { auto& o = obj[i];
        if (i < given) { if (!o.live) printf("cut %d\n", o.id); }
        else if (o.live) { if (o.layers == 3) printf("via %d %.3f %.3f\n", o.net, o.p[0].x, o.p[0].y); else printf("track %d %d %.3f %.3f %.3f %.3f\n", o.net, o.layers - 1, o.p[0].x, o.p[0].y, o.p[1].x, o.p[1].y); } }
    for (int n : todo) printf("open %d\n", n);
}
