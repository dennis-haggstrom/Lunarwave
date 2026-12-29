#!/usr/bin/env python3
"""A library to look at pages with, all of it made up: 30 films, 8 shows and
60 channels, with long and short titles. Makes the files, then answers like
TMDB and like an IPTV provider until it is stopped, so the server fills in
stories, pictures and a guide by itself.

Usage: pretend-library.py <folder> <port>"""
import hashlib, json, os, re, subprocess, sys, time, urllib.parse
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

ROOT, PORT = os.path.abspath(sys.argv[1]), int(sys.argv[2])
FILMS = """Amber Road|Blue Harbour|Copper Sky|Dark Meadow|Ember|Frostline|Glass Orchard|Halcyon Drift|Juniper|Kestrel
The Extraordinarily Long Journey of Captain Bartholomew and the Lighthouse at the End|Iron Tide The Return of the Northern Fleet
Last Light Over Vinga|Midnight Ferry|Nightjar|Old Salt|Paper Lanterns|Quiet Engines|Redwood|Silver Coast|Tidewater|Under the Ice
Violet Hour|Winterhamn|Yellow Line|Zenith|A Small Boat|Beacon|Cinder|Driftwood""".replace("\n", "|").split("|")
SHOWS = """Archipelago|Black Fjord|Coastguard|Deep Signal|Eastern Station|Foghorn|Harbour Lights
The Remarkable Case Files of Inspector Lindqvist""".replace("\n", "|").split("|")
SOON = [f"{a} {b}" for a in ("Northern", "Hidden", "Distant and Almost Entirely Forgotten") for b in ("Lights", "Shores", "Signals", "Islands", "Winters", "Letters", "Ferries")]
EPISODES = ["Pilot", "The Ferry", "What the Harbour Master Really Saw That Night in November", "Fog"]
STORY = ("When a storm cuts the island off from the mainland, a ferry pilot and a stubborn lighthouse keeper have one night to bring "
         "everyone home. What they find out on the water changes how they see each other, the island and the sea itself.")


def ffmpeg(*args):
    subprocess.run(["ffmpeg", "-y", "-loglevel", "error", *args], check=True)


def make_files():
    os.makedirs(ROOT, exist_ok=True)
    clip = f"{ROOT}/clip.mkv"
    ffmpeg("-f", "lavfi", "-i", "testsrc2=size=640x360:rate=24:duration=90", "-f", "lavfi", "-i", "sine=frequency=300:duration=90",
           "-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", "yuv420p", "-c:a", "aac", clip)
    ffmpeg("-i", clip, "-c", "copy", f"{ROOT}/channel.ts")

    def link(path):
        os.makedirs(os.path.dirname(path), exist_ok=True)
        if not os.path.exists(path):
            os.link(clip, path)

    for i, t in enumerate(FILMS):
        link(f"{ROOT}/movies/{t} ({1990 + i})/{t}.mkv")
    for i, t in enumerate(SHOWS):
        for season in range(1, 4 if i == 0 else 2):
            for e in range(1, len(EPISODES) + 1):
                link(f"{ROOT}/shows/{t}/Season {season}/{t} S{season:02}E{e:02}.mkv")
    # Bright and dark pictures: text has to be readable on both.
    for i, (a, b) in enumerate([("0x174a43", "0xe8c07a"), ("0x1b2350", "0xe9eef8"), ("0x4a1520", "0x0a0a12"), ("0x3d5a1c", "0xd0e0a0")]):
        for kind, size in (("poster", "500x750"), ("wide", "1280x720"), ("face", "185x278")):
            ffmpeg("-f", "lavfi", "-i", f"gradients=s={size}:c0={a}:c1={b}:x0=0:y0=0:x1=100:y1=700:d=1:speed=0.00001", "-frames:v", "1", f"{ROOT}/{kind}{i}.jpg")


def pictures(i):
    return {"poster_path": f"/poster{i % 4}-{i}.jpg", "backdrop_path": f"/wide{i % 4}-{i}.jpg"}


def film(i):
    everything = FILMS + SOON
    title = everything[i % len(everything)]
    x = {"id": i, "title": title, "overview": STORY, "tagline": "Some lights never go out.", "runtime": 118, "vote_average": 7.4,
         "release_date": f"{1990 + i}-05-04" if i < len(FILMS) else time.strftime("%Y-%m-%d", time.gmtime(time.time() + (i % 40) * 86400)),
         "genres": [{"id": n, "name": g} for n, g in enumerate(["Adventure", "Drama", "Mystery", "Thriller"])], **pictures(i)}
    if i < len(FILMS) and i % 5 == 0:
        x["belongs_to_collection"] = {"id": 77, "name": "The Northern Fleet and Lighthouse Collection", **pictures(1)}
    people = ["Alva Lind", "Bo Wester-Johansson af Klinteberg", "Cleo Marsh", "Dag Ek", "Edda Storm", "Finn Holm"]
    x["credits"] = {"cast": [{"id": n, "name": p, "character": "The Harbour Master's Oldest Friend", "profile_path": f"/face{n % 4}-{n}.jpg", "order": n} for n, p in enumerate(people)]}
    x["aggregate_credits"] = {"cast": [{**c, "roles": [{"character": c["character"], "episode_count": 3}]} for c in x["credits"]["cast"]]}
    x["videos"] = {"results": [{"site": "YouTube", "type": "Trailer", "key": "xxxxxxxxxxx", "official": True, "iso_639_1": "en"}]}
    x["release_dates"] = {"results": [{"iso_3166_1": "US", "release_dates": [{"certification": "PG-13", "type": 3, "release_date": x["release_date"]}]}]}
    x["content_ratings"] = {"results": [{"iso_3166_1": "US", "rating": "TV-14"}]}
    x["images"] = {"logos": []}
    return x


def show(i):
    x = film(1000 + i)
    x.pop("title")
    title = SHOWS[i] if i < len(SHOWS) else SOON[i % len(SOON)]
    x.update(id=1000 + i, name=title, first_air_date="2019-03-01", episode_run_time=[48], seasons=[], **pictures(i))
    return x


def season(n):
    return {"season_number": n, "episodes": [{"episode_number": e + 1, "season_number": n, "name": t, "overview": STORY, "still_path": f"/wide{e % 4}-s{e}.jpg", "runtime": 48,
                                              "air_date": f"2024-03-0{e + 1}"} for e, t in enumerate(EPISODES)]}


def playlist(base):
    out = "#EXTM3U\n"
    for i in range(60):
        name = f"SE: Channel {i + 1}" + (" with a rather long name HD" if i % 7 == 3 else "")
        out += f'#EXTINF:-1 tvg-id="c{i}" group-title="{["Sverige", "Sport", "Film", "Nyheter", "Barn"][i % 5]}",{name}\n{base}/channel.ts\n'
    return out


def guide():
    titles = ["Morgonnyheterna", "Football: Northern Coast United against Southern Harbour Athletic, extra time", "Harbour Lights", "Weather", "The Late Film"]
    now, out = int(time.time()) // 1800 * 1800, ['<?xml version="1.0"?><tv>']
    at = lambda t: time.strftime("%Y%m%d%H%M%S +0000", time.gmtime(t))
    for i in range(60):
        out.append(f'<channel id="c{i}"><display-name>Channel {i + 1}</display-name></channel>')
        for k in range(-2, 12):
            t = now + k * 3600 + i % 2 * 1800
            out.append(f'<programme start="{at(t)}" stop="{at(t + 3600)}" channel="c{i}"><title>{titles[(i + k) % 5]}</title><desc>{STORY}</desc><icon src="http://127.0.0.1:{PORT}/t/p/w500/wide{(i + k) % 4}-{i}.jpg"/></programme>')
    return "".join(out) + "</tv>"


class Answer(BaseHTTPRequestHandler):
    def log_message(self, *a):
        pass

    def say(self, body, kind="application/json"):
        body = body if isinstance(body, bytes) else (body if isinstance(body, str) else json.dumps(body)).encode()
        self.send_response(200)
        self.send_header("Content-Type", kind)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        try:
            self.wfile.write(body)
        except OSError:
            pass  # the player closed the channel

    def do_GET(self):
        url = urllib.parse.urlparse(self.path)
        path, q = url.path, dict(urllib.parse.parse_qsl(url.query))
        page = int(q.get("page", 1))
        some = lambda f, a, n, kind=None: {"results": [{**f(a + i), **({"media_type": kind} if kind else {})} for i in range(n)] if page < 3 else []}
        if path == "/list.m3u":
            return self.say(playlist(f"http://127.0.0.1:{PORT}"), "audio/x-mpegurl")
        if path == "/guide.xml":
            return self.say(guide(), "text/xml")
        if path == "/channel.ts":
            return self.say(open(f"{ROOT}/channel.ts", "rb").read(), "video/mp2t")
        if m := re.match(r"/t/p/\w+/(poster|wide|face)(\d)", path):
            return self.say(open(f"{ROOT}/{m[1]}{m[2]}.jpg", "rb").read(), "image/jpeg")
        if path == "/3/search/movie":
            return self.say({"results": [film(FILMS.index(t)) for t in FILMS if t == q.get("query")]})
        if path == "/3/search/tv":
            return self.say({"results": [show(SHOWS.index(t)) for t in SHOWS if t == q.get("query")]})
        if m := re.match(r"/3/tv/(\d+)/season/(\d+)$", path):
            return self.say(season(int(m[2])))
        if m := re.match(r"/3/collection/(\d+)", path):
            return self.say({"id": 77, "name": "The Northern Fleet and Lighthouse Collection", "overview": STORY, "parts": [film(i) for i in range(0, 30, 5)], **pictures(1)})
        if m := re.match(r"/3/(movie|tv)/(\d+)(/.*)?$", path):
            x = film(int(m[2])) if m[1] == "movie" else show(int(m[2]) - 1000)
            sub = (m[3] or "/").strip("/")
            return self.say(x.get(sub, {"results": []}) if sub else x)
        if path == "/3/trending/all/week" or path == "/3/search/multi":
            return self.say({"results": some(film, 30, 10, "movie")["results"] + some(show, 8, 10, "tv")["results"]})
        if path.startswith("/3/tv/") or path == "/3/discover/tv":
            return self.say(some(show, 8, 20))
        if path.startswith("/3/movie/") or path == "/3/discover/movie":
            return self.say(some(film, 30, 20))
        self.send_error(404)


make_files()
print("ready", flush=True)
ThreadingHTTPServer(("127.0.0.1", PORT), Answer).serve_forever()
