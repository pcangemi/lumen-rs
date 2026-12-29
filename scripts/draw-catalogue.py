#!/usr/bin/env python3
"""Draw the plans of the catalogue: scenes/catalogue/*.plan.json and index.json.

Each level of a home is a grid of cells: letters are rooms, a dot is the outside. Walls are drawn
wherever two letters differ. Only walls, doors, windows, stairs and roofs are drawn; Lumen arranges
the equipment and furniture.
These homes are typical layouts designed for Lumen. They describe no real property.
"""
import json
import math
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
OUT = ROOT / 'scenes/catalogue'
OUTER, INNER = 0.30, 0.08
ROOMS = {
    'S': 'Studio / cuisine', 'L': 'Séjour / cuisine', 'V': 'Séjour', 'K': 'Cuisine', 'H': 'Entrée',
    'G': 'Dégagement', 'J': 'Dégagement 2', 'B': 'Salle de bain', 'D': "Salle d'eau", 'W': 'WC', 'P': 'Suite parentale',
    'C': 'Chambre 1', 'E': 'Chambre 2', 'F': 'Chambre 3', 'I': 'Chambre 4', 'O': 'Bureau',
    'R': 'Dressing', 'Y': 'Buanderie', 'Q': "Salle d'eau suite", 'X': 'Chambre 5',
    # Only in homes on several levels.
    'T': 'Palier', 'U': 'Palier 2', 'M': 'Mezzanine', 'A': 'Grenier aménagé', 'Z': 'WC étage', 'N': 'Salon TV',
}
TILED, WET = 'KBDWYQZ', 'BDQ'
FLOOR = 0.30  # Between a ceiling and the floor above.
WINDOWS = {  # width, sill, head, sashes
    'w': (1.20, 0.90, 2.15, 2), 'n': (0.80, 0.90, 2.15, 1), 'b': (0.60, 1.35, 2.15, 1),
    'f': (1.40, 0.0, 2.15, 2), 'g': (2.20, 0.0, 2.15, 2),
}


# In assets/textures/moods.json.
MOODS = ('lin', 'terre', 'petrole', 'blanc', 'olive', 'cacao')


class Home:
    def __init__(self, id, title, kind, cols, rows, grid, doors, windows, entrance, about, height=2.5,
                 stairs=(), voids=(), roof=None):
        self.stairs, self.voids, self.roof = list(stairs), list(voids), roof
        self.gaps = []  # Under the stairs, and over the holes of the floor.
        self.id, self.title, self.kind, self.about = id, title, kind, about
        self.grid, self.doors, self.windows, self.entrance = grid, doors, windows, entrance
        self.height = height
        self.xs = [round(sum(cols[:i]), 3) for i in range(len(cols) + 1)]
        self.zs = [round(sum(rows[:i]), 3) for i in range(len(rows) + 1)]
        assert len(grid) == len(rows) and all(len(r) == len(cols) for r in grid), id
        self.walls = []

    def at(self, i, k):
        inside = 0 <= k < len(self.grid) and 0 <= i < len(self.grid[0])
        return self.grid[k][i] if inside else '.'

    def edges(self):
        """Merged wall lines: (axis, line, first, last, outside side or 0, [(cell, a, b)])."""
        lines = []
        for axis, planes, spans in (('z', self.xs, self.zs), ('x', self.zs, self.xs)):
            for p in range(len(planes)):
                run = None
                for s in range(len(spans)):
                    a, b = '.', '.'
                    if s < len(spans) - 1:
                        a, b = (self.at(p - 1, s), self.at(p, s)) if axis == 'z' else (self.at(s, p - 1), self.at(s, p))
                    side = 0 if '.' not in (a, b) else (-1 if a == '.' else 1)
                    if a == b:
                        run = None
                        continue
                    if run is None or run['side'] != side:
                        run = {'axis': axis, 'plane': planes[p], 'line': p, 'side': side, 'first': s, 'cells': []}
                        lines.append(run)
                    run['cells'].append((s, a, b))
                    run['last'] = s + 1
        return lines

    def build(self):
        for index, run in enumerate(self.edges()):
            spans = self.zs if run['axis'] == 'z' else self.xs
            start, end = spans[run['first']], spans[run['last']]
            thick = OUTER if run['side'] else INNER
            plane = run['plane'] + run['side'] * thick / 2
            if run['side']:
                # Reach the outer corner, except where the building turns inward.
                def outside(s, beyond):
                    p, d = run['line'], (0 if run['side'] < 0 else -1)
                    i, k = (p + d, beyond) if run['axis'] == 'z' else (beyond, p + d)
                    return self.at(i, k) == '.'
                start -= OUTER if outside(run['first'], run['first'] - 1) else 0
                end += OUTER if outside(run['last'], run['last']) else 0
            else:
                start, end = start - INNER / 2, end + INNER / 2
            at = (lambda v: [round(plane, 3), round(v, 3)]) if run['axis'] == 'z' else (lambda v: [round(v, 3), round(plane, 3)])
            wall = {'name': f'Mur {index + 1}', 'start': at(start), 'end': at(end), 'thickness': thick, 'openings': []}
            self.walls.append((run, start, wall))

    def shared(self, a, b):
        """Longest straight stretch of wall between two rooms, as (run, origin, wall, from, to)."""
        best = None
        for run, origin, wall in self.walls:
            spans = self.zs if run['axis'] == 'z' else self.xs
            stretch = None
            for s, p, q in run['cells'] + [(None, None, None)]:
                if {p, q} == {a, b}:
                    stretch = (stretch or (spans[s], None))[0], spans[s + 1]
                elif stretch:
                    if best is None or stretch[1] - stretch[0] > best[4] - best[3]:
                        best = (run, origin, wall, *stretch)
                    stretch = None
        assert best, f'{self.id}: {a} and {b} do not touch'
        return best

    def facade(self, room, side):
        axis, sign = {'N': ('x', -1), 'S': ('x', 1), 'W': ('z', -1), 'E': ('z', 1)}[side]
        best = None
        for run, origin, wall in self.walls:
            if run['axis'] != axis or run['side'] != sign:
                continue
            spans = self.zs if axis == 'z' else self.xs
            mine = [s for s, p, q in run['cells'] if room in (p, q)]
            if mine and (best is None or spans[mine[-1] + 1] - spans[mine[0]] > best[4] - best[3]):
                best = (run, origin, wall, spans[mine[0]], spans[mine[-1] + 1])
        assert best, f'{self.id}: {room} has no facade {side}'
        return best

    def open(self):
        for n, (a, b, where) in enumerate(self.doors):
            run, origin, wall, first, last = self.shared(a, b)
            if where.startswith('p'):
                width = min(float(where[1:] or 1.2), last - first - 0.2)
                offset = (first + last - width) / 2 - origin
                wall['openings'].append({'name': f'Passage {n + 1}', 'kind': 'passage', 'offset': round(offset, 3),
                                         'width': round(width, 3), 'bottom': 0.0, 'top': 2.2})
                continue
            width, corner = 0.84, 0.12
            if '@' in where:  # A place on the wall, for a door beside a stair.
                offset = float(where.split('@')[1]) - origin
                assert first < offset + origin and offset + origin + width < last, f'{self.id}: door of {b}'
            elif 'm' in where:
                offset = (first + last - width) / 2 - origin
            else:
                offset = (first + corner if 's' in where else last - corner - width) - origin
            # The leaf opens into the second room, against the nearest corner.
            second_after = next(q for _, p, q in run['cells'] if {p, q} == {a, b}) == b
            right = second_after if run['axis'] == 'x' else not second_after
            wall['openings'].append({
                'name': f'Porte {ROOMS[b]}', 'kind': 'door', 'offset': round(offset, 3), 'width': width, 'bottom': 0.0,
                'top': 2.07, 'hinge': 'end' if 'e' in where else 'start', 'swing': 'right' if right else 'left',
                'open': 85.0 if b not in 'BDQWY' else 40.0})
        for room, side, where in [self.entrance] if self.entrance else []:
            self.enter(room, side, where)
        self.glaze()

    def enter(self, room, side, where):
        run, origin, wall, first, last = self.facade(room, side)
        width = 0.94
        offset = {'s': first + 0.15, 'e': last - 0.15 - width, 'm': (first + last - width) / 2}[where] - origin
        inward_after = run['side'] < 0
        right = inward_after if run['axis'] == 'x' else not inward_after
        wall['openings'].append({'name': 'Entrée', 'kind': 'entrance', 'offset': round(offset, 3), 'width': width,
                                 'bottom': 0.0, 'top': 2.12, 'hinge': 'end' if where == 'e' else 'start',
                                 'swing': 'right' if right else 'left'})

    def glaze(self):
        for n, (room, side, kinds) in enumerate(self.windows):
            run, origin, wall, first, last = self.facade(room, side)
            if '@' in kinds:  # A place on the wall, for a window beside a stair.
                kinds, first = kinds[0], float(kinds.split('@')[1])
                last = first + WINDOWS[kinds][0] + 0.4
            total = sum(WINDOWS[k][0] for k in kinds)
            gap = (last - first - total) / (len(kinds) + 1)
            assert gap > 0.15, f'{self.id}: windows of {room} {side} do not fit'
            place = first
            for i, k in enumerate(kinds):
                width, sill, head, leaves = WINDOWS[k]
                place += gap
                wall['openings'].append({'name': f'Fenêtre {n + 1}.{i + 1}', 'kind': 'glazing', 'offset': round(place - origin, 3),
                                         'width': width, 'bottom': sill, 'top': head, 'leaves': leaves})
                place += width

    def headroom(self, x, z):
        """Free height, under the ceiling and the slopes of the roof."""
        free = self.height
        for slope in (self.roof or {}).get('slopes', []):
            up = (x - slope['low'][0]) * slope['rise'][0] + (z - slope['low'][1]) * slope['rise'][1]
            free = min(free, slope['height'] + up * math.tan(math.radians(slope['pitch'])))
        return free

    def area(self, letter):
        """Living area: under 1.80 m at least, without the stairs."""
        total = 0
        if self.gaps or self.roof:
            step = 0.02
            half = INNER / 2
            for k, row in enumerate(self.grid):
                for i, c in enumerate(row):
                    if c != letter:
                        continue
                    cut = lambda o: half if o not in (letter, '.') else 0
                    x0, x1 = self.xs[i] + cut(self.at(i - 1, k)), self.xs[i + 1] - cut(self.at(i + 1, k))
                    z0, z1 = self.zs[k] + cut(self.at(i, k - 1)), self.zs[k + 1] - cut(self.at(i, k + 1))
                    nx, nz = max(1, round((x1 - x0) / step)), max(1, round((z1 - z0) / step))
                    dx, dz = (x1 - x0) / nx, (z1 - z0) / nz
                    for a in range(nx):
                        x = x0 + (a + 0.5) * dx
                        for b in range(nz):
                            z = z0 + (b + 0.5) * dz
                            free = self.headroom(x, z) >= 1.8
                            free = free and not any(l[0] < x < h[0] and l[1] < z < h[1] for l, h in self.gaps)
                            total += dx * dz * free
            return total
        for k, row in enumerate(self.grid):
            for i, c in enumerate(row):
                if c != letter:
                    continue
                cut = lambda o: INNER / 2 if o not in (letter, '.') else 0
                w = self.xs[i + 1] - self.xs[i] - cut(self.at(i - 1, k)) - cut(self.at(i + 1, k))
                d = self.zs[k + 1] - self.zs[k] - cut(self.at(i, k - 1)) - cut(self.at(i, k + 1))
                total += w * d
        return total

    def middle(self, letter):
        """Centre of the largest cell of a room."""
        cells = [(i, k) for k, row in enumerate(self.grid) for i, c in enumerate(row) if c == letter]
        i, k = max(cells, key=lambda c: (self.xs[c[0] + 1] - self.xs[c[0]]) * (self.zs[c[1] + 1] - self.zs[c[1]]))
        return [round((self.xs[i] + self.xs[i + 1]) / 2, 3), round((self.zs[k] + self.zs[k + 1]) / 2, 3)]

    def level(self):
        """What this level says of itself in the plan, and its letters."""
        self.build()
        self.open()
        letters = list(dict.fromkeys(c for row in self.grid for c in row if c != '.'))
        rooms = []
        for c in letters:
            room = {'name': ROOMS[c], 'source_area': round(self.area(c), 2), 'label': self.middle(c)}
            if c in TILED:
                room['floor'] = 'tiles'
            if c in WET:
                room['walls'] = 'wall-tiles'
            rooms.append(room)
        for _, _, wall in self.walls:
            wall['openings'].sort(key=lambda o: o['offset'])
            for a, b in zip(wall['openings'], wall['openings'][1:]):
                assert a['offset'] + a['width'] < b['offset'], f"{self.id}: {a['name']} and {b['name']} overlap"
            if not wall['openings']:
                del wall['openings']
        level = {'ceiling_height': self.height, 'rooms': rooms, 'walls': [wall for _, _, wall in self.walls]}
        for key in ('stairs', 'voids', 'roof'):
            if getattr(self, key):
                level[key] = getattr(self, key)
        return level, letters

    def levels(self):
        return [self.level()]

    def write(self):
        drawn = self.levels()
        letters = [c for _, own in drawn for c in own]
        living = self.middle(next(c for c in letters if c in 'SLV'))
        total = sum(r['source_area'] for level, _ in drawn for r in level['rooms'])
        self.title = self.title.format(a=round(total))
        # The name of the file follows the area too, and the number of levels.
        self.id = f"{self.id.rsplit('-', 1)[0]}-{round(total)}" + (f'-{len(drawn)}n' if len(drawn) > 1 else '')
        first = drawn[0][0]
        plan = {
            'name': self.title, 'units': 'meters', 'ceiling_height': self.height,
            'source': {'author': 'Lumen', 'project': 'Catalogue', 'url': '', 'pages': [],
                       'status': 'Typical layout drawn for the Lumen catalogue. It describes no real property.',
                       'assumptions': ['Every dimension is a design choice.']},
            'rooms': first['rooms'], 'arrange': True,
            # Houses look onto a garden, flats onto a park.
            'environment': {'map': {'file': ('symmetrical_garden_02' if self.kind in ('Maison', 'Villa') else 'meadow_2') + '_8k.hdr',
                                    'intensity': 1.0}},
            'camera': {'from': [living[0] - 1.0, 1.4, living[1] - 1.0], 'target': [living[0], 1.1, living[1]], 'fov': 60},
            # Tiles take their color from the mood, like the walls and the furniture.
            'mood': self.mood,
            # Without a color or a surface, these are those of the mood.
            'finishes': {'tiles': {}, 'wall-tiles': {}},
            'walls': first['walls'],
        }
        if self.roof:
            plan['roof'] = self.roof
        if len(drawn) > 1:
            for key in ('ceiling_height', 'rooms', 'walls', 'roof'):
                plan.pop(key, None)
            plan['levels'] = [{'name': name, **level} for name, (level, _) in zip(self.names, drawn)]
        (OUT / f'{self.id}.plan.json').write_text(json.dumps(plan, ensure_ascii=False, indent=1) + '\n')
        entry = {'id': self.id, 'title': self.title, 'kind': self.kind, 'area': round(total, 1),
                'rooms': sum(c in 'SLVPCEFIXOMAN' for c in letters),
                 # One sleeps on the mezzanine of a home without a bedroom.
                 'bedrooms': sum(c in 'PCEFIX' for c in letters) or letters.count('M'),
                'about': self.about, 'main': next(i for i, c in enumerate(letters) if c in 'SLV')}
        if len(drawn) > 1:
            entry['levels'] = len(drawn)
        return entry


class House(Home):
    """A home on several levels: the lowest one says what the home is, the others follow."""

    def __init__(self, names, first, *others):
        self.__dict__ = first.__dict__
        self.names, self.homes = names, [first, *others]

    def levels(self):
        for below, above in zip(self.homes, self.homes[1:]):
            for stair in below.stairs:
                footprint, hole = stair_gaps(stair, below.height)
                below.gaps += footprint
                above.gaps += hole
            above.gaps += [(v['min'], v['max']) for v in above.voids]
        return [home.level() for home in self.homes]


def stair_gaps(stair, ceiling):
    """Plan rectangles under a stair, and those of the hole that Lumen opens above it."""
    path, half = stair['path'], stair['width'] / 2
    ways = [[(b[a] > p[a]) - (b[a] < p[a]) for a in (0, 1)] for p, b in zip(path, path[1:])]
    rects, length = [], 0
    for n, way in enumerate(ways):
        start = [path[n][a] + (way[a] * half if n else 0) for a in (0, 1)]
        end = [path[n + 1][a] - (way[a] * half if n < len(ways) - 1 else 0) for a in (0, 1)]
        run = sum(abs(e - s) for s, e in zip(start, end))
        length += run
        if run > 1e-3:
            side = [abs(way[1]) * half, abs(way[0]) * half]
            rects.append(([min(start[a], end[a]) - side[a] for a in (0, 1)], [max(start[a], end[a]) + side[a] for a in (0, 1)]))
        if n < len(ways) - 1:
            corner = path[n + 1]
            rects.append(([c - half for c in corner], [c + half for c in corner]))
            length += half * math.pi / 2
    risers = stair['steps']
    covered = math.floor((ceiling - 1.95) / ((ceiling + FLOOR) / risers) + 1e-6)
    cut = covered * length / (risers - 1)
    hole = [([*lo], [*hi]) for lo, hi in rects]
    for a in (0, 1):
        if ways[0][a] > 0:
            hole[0][0][a] += cut
        elif ways[0][a] < 0:
            hole[0][1][a] -= cut
    return rects, hole


def stair(path, width, steps):
    return {'name': 'Escalier', 'path': [list(map(float, p)) for p in path], 'width': width, 'steps': steps}


def slope(low, rise, height, pitch):
    return {'low': list(low), 'rise': list(rise), 'height': height, 'pitch': pitch}


def skylight(name, x, z, width=0.78, length=1.18):
    return {'name': name, 'center': [x, z], 'width': width, 'length': length}


HOMES = [
    # Studios
    Home('studio-20', 'Studio {a} m²', 'Studio', [1.9, 1.6], [3.9, 2.1], ['SS', 'BS'], [('S', 'B', 'e')],
         [('S', 'N', 'g')], ('S', 'S', 'e'), "Pièce de vie compacte, salle d'eau près de l'entrée"),
    Home('studio-25', 'Studio {a} m²', 'Studio', [2.0, 2.0], [4.5, 2.0], ['SS', 'BS'], [('S', 'B', 'e')],
         [('S', 'N', 'fn')], ('S', 'S', 'e'), 'Séjour lumineux et cuisine en fond de pièce'),
    Home('studio-29', 'Studio {a} m² avec entrée', 'Studio', [4.4, 1.9], [2.6, 2.2], ['SS', 'SB'], [('S', 'B', 's')],
         [('S', 'W', 'gn')], ('S', 'N', 'e'), 'Plan en longueur, façade vitrée'),
    Home('studio-33', 'Grand studio {a} m²', 'Studio', [2.1, 3.0], [5.0, 1.4, 0.8], ['SS', 'BH', 'BH'], [('H', 'S', 'e'), ('H', 'B', 'e')],
         [('S', 'N', 'gw')], ('H', 'S', 'e'), "Vraie entrée séparée, coin nuit et salon"),
    # One bedroom
    Home('t2-38', 'T2 {a} m²', 'T2', [3.6, 1.1, 1.8], [3.7, 2.1], ['LCC', 'LHB'], [('H', 'L', 'e'), ('H', 'C', 'm'), ('H', 'B', 'e')],
         [('L', 'N', 'g'), ('C', 'N', 'w')], ('H', 'S', 'm'), 'Deux pièces classique, tout en façade'),
    Home('t2-42', 'T2 {a} m²', 'T2', [4.0, 1.2, 1.8], [3.9, 2.1], ['LCC', 'LHB'], [('H', 'L', 'e'), ('H', 'C', 'm'), ('H', 'B', 'e')],
         [('L', 'N', 'g'), ('C', 'N', 'w'), ('L', 'W', 'n')], ('H', 'S', 'm'), "Séjour d'angle avec double exposition"),
    Home('t2-46', 'T2 {a} m² traversant', 'T2', [3.3, 1.0, 2.2], [3.7, 1.0, 2.9], ['LLL', 'HHB', 'CCB'],
         [('H', 'L', 'm'), ('H', 'C', 's'), ('H', 'B', 's')],
         [('L', 'N', 'gw'), ('C', 'S', 'w')], ('H', 'W', 'm'), 'Séjour au nord, chambre au calme au sud'),
    Home('t2-50', 'T2 {a} m² avec WC séparés', 'T2', [4.3, 1.3, 2.1], [4.0, 1.5, 1.2], ['LCC', 'LHB', 'LHW'],
         [('H', 'L', 'e'), ('H', 'C', 'm'), ('H', 'B', 's'), ('H', 'W', 'm')],
         [('L', 'N', 'g'), ('C', 'N', 'w'), ('L', 'W', 'w')], ('H', 'S', 'm'), 'Grand séjour, WC indépendants'),
    Home('t2-54', 'T2 {a} m² avec cuisine séparée', 'T2', [4.2, 1.3, 2.4], [4.1, 0.9, 2.0], ['VCC', 'VHB', 'KHB'],
         [('H', 'V', 'm'), ('H', 'C', 'm'), ('H', 'B', 'e'), ('H', 'K', 'e')],
         [('V', 'N', 'g'), ('C', 'N', 'w'), ('K', 'W', 'n')], ('H', 'S', 'm'), 'Cuisine fermée et séjour indépendant'),
    Home('t2-60', 'T2 {a} m² avec dressing', 'T2', [4.6, 1.3, 1.5, 1.6], [4.2, 1.2, 1.4], ['LCCC', 'LHHR', 'LHBB'],
         [('H', 'L', 'e'), ('H', 'C', 's'), ('H', 'R', 'm'), ('H', 'B', 'e')],
         [('L', 'N', 'g'), ('C', 'N', 'ww'), ('L', 'W', 'w')], ('H', 'S', 'm'), 'Chambre généreuse et dressing'),
    # Two bedrooms
    Home('t3-58', 'T3 {a} m²', 'T3', [3.0, 1.2, 1.7, 3.9], [3.7, 1.1, 2.0], ['CEEL', 'GGGL', 'BWYL'],
         [('G', 'C', 'e'), ('G', 'E', 'e'), ('G', 'B', 'e'), ('G', 'W', 's'), ('G', 'Y', 'e'), ('G', 'L', 'm')],
         [('C', 'N', 'w'), ('E', 'N', 'w'), ('L', 'N', 'g'), ('L', 'E', 'w')], ('L', 'S', 's'), 'Deux chambres côte à côte'),
    Home('t3-63', 'T3 {a} m²', 'T3', [2.2, 1.0, 2.9, 3.9], [3.7, 1.1, 2.2], ['CCEL', 'GGGL', 'BWHL'],
         [('G', 'C', 'e'), ('G', 'E', 'e'), ('G', 'B', 'e'), ('G', 'W', 'm'), ('H', 'L', 'e'), ('H', 'G', 'p1.2')],
         [('C', 'N', 'w'), ('E', 'N', 'w'), ('L', 'N', 'g'), ('L', 'E', 'w')], ('H', 'S', 'm'), 'Entrée indépendante, espace nuit séparé'),
    Home('t3-68', 'T3 {a} m² traversant', 'T3', [3.2, 1.1, 2.0, 2.9], [4.3, 1.2, 3.0], ['LLLL', 'HHGG', 'CCBE'],
         [('H', 'L', 'm'), ('H', 'C', 's'), ('G', 'B', 'e'), ('G', 'E', 'e'), ('H', 'G', 'p0.95')],
         [('L', 'N', 'gg'), ('C', 'S', 'w'), ('E', 'S', 'w')], ('H', 'W', 'm'), 'Séjour toute largeur, chambres au calme'),
    Home('t3-72', 'T3 {a} m²', 'T3', [2.3, 1.0, 2.8, 4.4], [4.0, 1.2, 2.3], ['CCEL', 'GGGL', 'BWHL'],
         [('G', 'C', 'e'), ('G', 'E', 'e'), ('G', 'B', 'e'), ('G', 'W', 'm'), ('H', 'L', 'e'), ('H', 'G', 'p1.4')],
         [('C', 'N', 'w'), ('E', 'N', 'w'), ('L', 'N', 'g'), ('L', 'E', 'gw')], ('H', 'S', 'm'), "Grand séjour d'angle"),
    Home('t3-76', 'T3 {a} m² avec suite', 'T3', [2.0, 1.6, 1.3, 4.6], [3.8, 2.0, 2.7], ['PPPL', 'QGGL', 'EEHL'],
         [('G', 'P', 'e'), ('P', 'Q', 's'), ('G', 'E', 's'), ('H', 'G', 'p0.95'), ('H', 'L', 'e')],
         [('P', 'N', 'w'), ('E', 'W', 'w'), ('L', 'N', 'g'), ('L', 'E', 'w'), ('L', 'S', 'w')], ('H', 'S', 'm'), "Suite parentale avec salle d'eau"),
    Home('t3-80', 'T3 {a} m² avec cuisine séparée', 'T3', [3.2, 1.2, 1.9, 3.3], [4.6, 1.3, 2.9], ['VVVK', 'HHGG', 'CCBE'],
         [('H', 'V', 'm'), ('H', 'C', 's'), ('G', 'B', 'e'), ('G', 'E', 'e'), ('H', 'G', 'p1.0'), ('G', 'K', 'm')],
         [('V', 'N', 'gg'), ('K', 'N', 'w'), ('C', 'S', 'w'), ('E', 'S', 'w')], ('H', 'W', 'm'), 'Esprit ancien : cuisine et séjour distincts', 2.7),
    # Three bedrooms and more
    Home('t4-82', 'T4 {a} m²', 'T4', [3.1, 1.2, 1.7, 2.9, 4.2], [3.7, 1.1, 2.3], ['CEEFL', 'GGGGL', 'BWYHL'],
         [('G', 'C', 'e'), ('G', 'E', 'e'), ('G', 'F', 's'), ('G', 'B', 'e'), ('G', 'W', 's'), ('G', 'Y', 'e'), ('H', 'L', 'e'), ('H', 'G', 'p1.4')],
         [('C', 'N', 'w'), ('E', 'N', 'w'), ('F', 'N', 'w'), ('L', 'N', 'g'), ('L', 'E', 'w')], ('H', 'S', 'm'), 'Trois chambres en façade'),
    Home('t4-90', 'T4 {a} m² traversant', 'T4', [3.2, 1.2, 2.2, 3.4], [4.6, 1.3, 3.2], ['LLLC', 'HHGG', 'EEBF'],
         [('H', 'L', 'm'), ('H', 'E', 's'), ('G', 'B', 'e'), ('G', 'F', 'e'), ('G', 'C', 's'), ('H', 'G', 'p1.0')],
         [('L', 'N', 'gg'), ('C', 'N', 'w'), ('E', 'S', 'w'), ('F', 'S', 'w')], ('H', 'W', 'm'), 'Double exposition nord et sud'),
    Home('t4-98', 'T4 {a} m² avec suite', 'T4', [2.2, 1.4, 2.0, 0.9, 1.4, 1.5, 4.6], [3.9, 1.2, 2.4], ['PPEEFFL', 'GGGGGGL', 'QBBWYHL'],
         [('G', 'P', 'e'), ('G', 'E', 'e'), ('G', 'F', 's'), ('G', 'Q', 'e'), ('G', 'B', 'e'), ('G', 'W', 'm'), ('G', 'Y', 'm'), ('H', 'L', 'e'), ('H', 'G', 'p1.0')],
         [('P', 'N', 'w'), ('E', 'N', 'w'), ('F', 'N', 'w'), ('L', 'N', 'g'), ('L', 'E', 'gw')], ('H', 'S', 'm'), 'Belles chambres, deux salles de bains'),
    Home('t5-112', 'T5 {a} m²', 'T5', [3.1, 2.9, 2.9, 1.5, 4.8], [3.7, 1.2, 1.3, 2.4], ['CEFFL', 'GGGGL', 'BWOHL', 'BYOHL'],
         [('G', 'C', 'e'), ('G', 'E', 'e'), ('G', 'F', 's'), ('G', 'B', 'e'), ('G', 'W', 's'), ('G', 'O', 's'), ('B', 'Y', 'm'), ('H', 'L', 'e'), ('H', 'G', 'p1.0')],
         [('C', 'N', 'w'), ('E', 'N', 'w'), ('F', 'N', 'ww'), ('L', 'N', 'g'), ('L', 'E', 'gw'), ('O', 'S', 'w')], ('H', 'S', 'm'), 'Appartement familial avec bureau'),
    Home('loft-85', 'Loft {a} m²', 'T2', [3.4, 1.4, 5.6], [4.8, 1.3, 2.3], ['PPL', 'QHL', 'QHL'],
         [('H', 'P', 'm'), ('H', 'Q', 's'), ('H', 'L', 'p1.6')],
         [('L', 'N', 'gg'), ('L', 'E', 'gg'), ('P', 'N', 'ww')], ('H', 'S', 'm'), 'Grand volume ouvert, hauteur 3 m', 3.0),
    # Houses on one level
    Home('maison-80', 'Maison {a} m²', 'Maison', [4.6, 1.2, 2.0, 1.2], [3.6, 1.1, 1.9, 2.8], ['LCCC', 'LGGG', 'LGBB', 'LEEE'],
         [('G', 'L', 'm'), ('G', 'C', 'e'), ('G', 'B', 's'), ('G', 'E', 'm')],
         [('L', 'N', 'g'), ('L', 'W', 'gw'), ('C', 'N', 'w'), ('E', 'E', 'n'), ('E', 'S', 'w'), ('B', 'E', 'b')], ('L', 'S', 'e'), 'Plain-pied simple, deux chambres'),
    Home('maison-95', 'Maison {a} m²', 'Maison', [5.2, 1.3, 2.0, 2.9], [3.6, 1.2, 3.4], ['LCCE', 'LGGG', 'LHBF'],
         [('H', 'G', 'p1.0'), ('H', 'L', 'e'), ('G', 'C', 's'), ('G', 'E', 's'), ('G', 'B', 'e'), ('G', 'F', 's')],
         [('L', 'N', 'g'), ('L', 'W', 'gg'), ('C', 'N', 'w'), ('E', 'N', 'w'), ('F', 'S', 'w'), ('B', 'S', 'b')], ('H', 'S', 'm'), 'Trois chambres et séjour traversant'),
    Home('maison-110', 'Maison {a} m² en L', 'Maison', [3.3, 3.0, 1.3, 5.4], [3.8, 1.2, 2.6, 2.2], ['CE..', 'GGGL', 'BFHL', 'YFHL'],
         [('G', 'C', 'e'), ('G', 'E', 's'), ('G', 'B', 'e'), ('B', 'Y', 'e'), ('G', 'F', 's'), ('H', 'G', 'p1.0'), ('H', 'L', 'e')],
         [('C', 'N', 'w'), ('E', 'N', 'w'), ('F', 'S', 'w'), ('L', 'N', 'gg'), ('L', 'E', 'gw'), ('B', 'W', 'b')], ('H', 'S', 'm'), 'Plan en L autour de la terrasse'),
    Home('maison-125', 'Maison {a} m² avec suite', 'Maison', [6.0, 1.4, 2.4, 3.6], [4.0, 1.3, 2.0, 2.4], ['LCCE', 'LGGG', 'LHBP', 'LHQP'],
         [('H', 'G', 'p1.1'), ('H', 'L', 'e'), ('G', 'C', 's'), ('G', 'E', 's'), ('G', 'B', 'e'), ('G', 'P', 's'), ('P', 'Q', 'm')],
         [('L', 'N', 'gg'), ('L', 'W', 'gg'), ('C', 'N', 'w'), ('E', 'N', 'w'), ('P', 'S', 'w'), ('P', 'E', 'f'), ('Q', 'S', 'b')], ('H', 'S', 'm'), 'Suite parentale au calme, grand séjour'),
    # Villas on one level
    Home('villa-140', 'Villa {a} m²', 'Villa', [3.8, 2.2, 1.5, 3.2, 4.2], [4.2, 1.3, 4.6], ['PQRCE', 'GGGGG', 'LLLHF'],
         [('G', 'P', 's'), ('P', 'Q', 'e'), ('G', 'C', 's'), ('G', 'E', 's'), ('H', 'G', 'p1.4'), ('H', 'L', 'e'), ('G', 'F', 'e'), ('G', 'R', 'm')],
         [('P', 'N', 'f'), ('C', 'N', 'w'), ('E', 'N', 'ww'), ('L', 'S', 'gg'), ('L', 'W', 'g'), ('F', 'S', 'w'), ('F', 'E', 'w'), ('Q', 'N', 'b')], ('H', 'S', 'm'), 'Quatre chambres ouvertes sur le jardin', 2.7),
    Home('villa-150', 'Villa {a} m² en U', 'Villa', [4.0, 1.3, 6.4, 1.3, 4.0], [4.2, 2.4, 4.8], ['PG.JC', 'QG.JB', 'EHLLO'],
         [('G', 'P', 'e'), ('P', 'Q', 's'), ('H', 'G', 'p1.0'), ('H', 'L', 'm'), ('H', 'E', 's'), ('J', 'L', 'p1.0'), ('J', 'C', 'e'), ('J', 'B', 'm'), ('L', 'O', 's')],
         [('P', 'N', 'g'), ('P', 'W', 'w'), ('C', 'N', 'g'), ('L', 'N', 'gg'), ('L', 'S', 'gg'), ('G', 'E', 'f'), ('J', 'W', 'f'), ('E', 'W', 'w'), ('O', 'E', 'w'), ('B', 'E', 'b'), ('Q', 'W', 'b')], ('H', 'S', 'm'), 'Deux ailes autour du patio, galeries vitrées', 2.7),
    Home('villa-190', 'Villa {a} m²', 'Villa', [4.0, 2.4, 1.6, 3.5, 3.5, 3.5], [4.4, 1.5, 2.6, 3.0], ['PQRCFI', 'GGGGGG', 'EBHLLL', 'EYHLLL'],
         [('G', 'P', 's'), ('P', 'Q', 's'), ('G', 'R', 'm'), ('G', 'C', 's'), ('G', 'F', 's'), ('G', 'I', 's'), ('G', 'E', 's'), ('G', 'B', 'e'), ('B', 'Y', 'e'), ('H', 'G', 'p1.2'), ('H', 'L', 'm')],
         [('P', 'N', 'g'), ('C', 'N', 'g'), ('F', 'N', 'g'), ('I', 'N', 'g'), ('E', 'S', 'w'), ('E', 'W', 'w'), ('L', 'S', 'ggg'), ('L', 'E', 'g'), ('Q', 'N', 'b')], ('H', 'S', 'm'), 'Très grand séjour, cinq chambres', 2.8),
    Home('villa-220', 'Villa {a} m²', 'Villa', [4.2, 2.6, 4.0, 1.6, 7.4], [4.4, 1.5, 2.6, 2.6], ['PQCCL', 'GGGGL', 'EBFHL', 'EYFHL'],
         [('G', 'P', 's'), ('P', 'Q', 's'), ('G', 'C', 's'), ('G', 'E', 's'), ('G', 'B', 'e'), ('B', 'Y', 'e'), ('G', 'F', 's'), ('H', 'G', 'p1.3'), ('H', 'L', 'm')],
         [('P', 'N', 'g'), ('C', 'N', 'gw'), ('E', 'S', 'w'), ('E', 'W', 'w'), ('F', 'S', 'g'), ('L', 'N', 'gg'), ('L', 'E', 'ggg'), ('L', 'S', 'gg'), ('Q', 'N', 'b')], ('H', 'S', 'm'), 'Séjour cathédrale, quatre chambres', 3.0),
    # Under a roof, and on several levels
    Home('studio-25', 'Studio sous les toits {a} m²', 'Studio', [3.9, 2.3], [2.6, 2.6], ['SS', 'SB'], [('S', 'B', 's')],
         [('S', 'W', 'f')], ('S', 'E', 'e'), 'Charme des pentes, lumière du toit', 2.5,
         roof={'slopes': [slope([0, 0], [0, 1], 1.15, 42), slope([0, 5.2], [0, -1], 1.15, 42)],
               'windows': [skylight('Fenêtre de toit 1', 1.5, 4.35), skylight('Fenêtre de toit 2', 3.0, 4.35), skylight('Fenêtre de toit 3', 5.1, 4.35, 0.55, 0.98)]}),
    House(['Niveau bas', 'Mezzanine'],
          Home('loft-60', 'Loft {a} m² avec mezzanine', 'T2', [2.4, 1.4, 4.4], [2.3, 3.7], ['BHL', 'LLL'],
               [('H', 'B', 'e'), ('H', 'L', 'p1.2')], [('L', 'E', 'gg'), ('L', 'S', 'g@5.4')], ('H', 'N', 'm'),
               'Séjour sur deux hauteurs, chambre en mezzanine', 2.4, stairs=[stair([[4.3, 5.55], [0.95, 5.55]], 0.85, 15)]),
          Home('', '', '', [2.4, 1.4, 4.4], [2.3, 3.7], ['DMM', 'MMM'], [('M', 'D', 's')],
               [('M', 'E', 'g'), ('M', 'W', 'n')], None, '', 2.4,
               voids=[{'name': 'Vide sur séjour', 'min': [5.1, 0.0], 'max': [8.2, 6.0]}])),
    House(['Rez-de-chaussée', 'Étage'],
          Home('maison-125', 'Maison {a} m² à étage', 'Maison', [5.0, 2.1, 2.6], [3.4, 1.3, 2.3], ['VHK', 'VHW', 'VHY'],
               [('H', 'V', 'e'), ('H', 'K', 'e'), ('H', 'W', 'm'), ('H', 'Y', 's')],
               [('V', 'N', 'g'), ('V', 'W', 'gg'), ('V', 'S', 'w'), ('K', 'N', 'w')], ('H', 'S', 'e'),
               "Séjour traversant, trois chambres à l'étage", stairs=[stair([[5.515, 5.95], [5.515, 2.1]], 0.95, 16)]),
          Home('', '', '', [5.0, 2.1, 2.6], [3.4, 3.6], ['CTF', 'ETB'],
               [('T', 'C', 's@1.1'), ('T', 'E', 'e@5.3'), ('T', 'F', 'e'), ('T', 'B', 'm')],
               [('C', 'N', 'w'), ('C', 'W', 'w'), ('E', 'W', 'w'), ('E', 'S', 'w'), ('F', 'N', 'w'), ('B', 'S', 'b'), ('T', 'S', 'n')], None, '')),
    House(['Rez-de-chaussée', 'Combles'],
          Home('maison-110', 'Maison {a} m², combles aménagés', 'Maison', [5.4, 2.0, 2.8], [3.2, 1.2, 3.0], ['VHK', 'VHW', 'VHO'],
               [('H', 'V', 'e'), ('H', 'K', 'e'), ('H', 'W', 'm'), ('H', 'O', 's')],
               [('V', 'N', 'g'), ('V', 'W', 'gg'), ('V', 'S', 'g'), ('K', 'N', 'w'), ('O', 'S', 'w')], ('H', 'S', 'e'),
               'Plain-pied à vivre, trois chambres sous le toit', stairs=[stair([[5.9, 5.8], [5.9, 1.95]], 0.9, 16)]),
          Home('', '', '', [5.4, 2.0, 2.8], [3.7, 0.9, 2.8], ['CTF', 'ETF', 'ETB'],
               [('T', 'C', 's@1.08'), ('T', 'E', 'e@5.15'), ('T', 'F', 'm'), ('T', 'B', 's')],
               [('C', 'W', 'w'), ('E', 'W', 'w'), ('F', 'E', 'w')], None, '', 2.4,
               roof={'slopes': [slope([0, 0], [0, 1], 1.0, 45), slope([0, 7.4], [0, -1], 1.0, 45)],
                     'windows': [skylight('Fenêtre de toit 1', 2.7, 0.72), skylight('Fenêtre de toit 2', 2.7, 6.68), skylight('Fenêtre de toit 3', 6.4, 0.72), skylight('Fenêtre de toit 4', 8.8, 6.68)]})),
    House(['Niveau bas', 'Niveau haut'],
          Home('t3-90', 'Duplex {a} m²', 'T3', [2.4, 1.4, 4.0], [2.3, 3.7], ['DHL', 'LLL'],
               [('H', 'D', 'e'), ('H', 'L', 'p1.2')], [('L', 'E', 'gg'), ('L', 'N', 'g')], ('H', 'N', 'm'),
               'Le jour en bas, la nuit en haut', stairs=[stair([[3.9, 5.53], [0.47, 5.53], [0.47, 4.6]], 0.85, 16)]),
          Home('', '', '', [2.9, 2.0, 2.9], [3.4, 2.6], ['EBP', 'TTP'], [('T', 'E', 'm'), ('T', 'B', 'm'), ('T', 'P', 'm')],
               [('E', 'N', 'w'), ('P', 'E', 'ww'), ('B', 'N', 'b'), ('T', 'S', 'n')], None, '')),
    House(['Rez-de-chaussée', 'Étage', 'Grenier'],
          Home('maison-150', 'Maison de ville {a} m² sur trois niveaux', 'Maison', [3.6, 2.2], [4.4, 1.5, 3.1], ['LL', 'DH', 'OH'],
               [('H', 'L', 's'), ('H', 'D', 'm'), ('H', 'O', 'm')], [('L', 'N', 'gg'), ('O', 'S', 'w')], ('H', 'S', 's'),
               'Mitoyenne, grenier aménagé sous le toit', stairs=[stair([[5.33, 8.19], [5.33, 4.49]], 0.85, 16)]),
          Home('', '', '', [3.6, 2.2], [3.5, 2.1, 3.4], ['PP', 'BT', 'CT'], [('T', 'P', 's'), ('T', 'B', 'm'), ('T', 'C', 'm')],
               [('P', 'N', 'ww'), ('C', 'S', 'w')], None, '', stairs=[stair([[5.33, 8.19], [5.33, 4.49]], 0.85, 16)]),
          Home('', '', '', [3.6, 2.2], [3.5, 5.5], ['AA', 'EU'], [('U', 'A', 's'), ('U', 'E', 'm')], [], None, '', 2.4,
               roof={'slopes': [slope([0, 0], [0, 1], 1.0, 45), slope([0, 9.0], [0, -1], 1.0, 45)],
                     'windows': [skylight('Fenêtre de toit 1', 1.9, 0.72), skylight('Fenêtre de toit 2', 3.9, 0.72),
                                 skylight('Fenêtre de toit 3', 1.8, 8.28), skylight('Fenêtre de toit 4', 4.3, 8.28)]})),
    House(['Rez-de-chaussée', 'Étage'],
          Home('villa-210', 'Villa {a} m² à étage', 'Villa', [5.6, 2.6, 3.8], [4.2, 1.4, 3.6], ['VHK', 'VHW', 'VHO'],
               [('H', 'V', 's@4.4'), ('H', 'K', 'e@3.2'), ('H', 'W', 'm'), ('H', 'O', 's')],
               [('V', 'N', 'gg'), ('V', 'W', 'ggg'), ('V', 'S', 'g'), ('K', 'N', 'w'), ('O', 'S', 'w')], ('H', 'S', 'm'),
               'Suite parentale et trois chambres à l\'étage', 2.7,
               stairs=[stair([[6.16, 2.5], [6.16, 0.55], [7.64, 0.55], [7.64, 2.2]], 1.0, 17)]),
          Home('', '', '', [2.2, 3.4, 2.6, 3.8], [4.2, 1.6, 3.4], ['QPTC', 'BBTD', 'EETF'],
               [('T', 'P', 's@3.1'), ('P', 'Q', 'm'), ('T', 'C', 's@3.1'), ('T', 'B', 'm'), ('T', 'D', 'm'), ('T', 'E', 's'), ('T', 'F', 's')],
               [('P', 'N', 'g'), ('Q', 'N', 'b'), ('C', 'N', 'w'), ('E', 'S', 'ww'), ('F', 'S', 'w'), ('T', 'N', 'n')], None, '', 2.5)),
]

if __name__ == '__main__':
    OUT.mkdir(parents=True, exist_ok=True)
    for old in OUT.glob('*.plan.json'):
        old.unlink()
    # Neighbours in the catalogue do not look alike.
    for i, home in enumerate(HOMES):
        home.mood = MOODS[i % len(MOODS)]
    index = [home.write() for home in HOMES]
    assert len({entry['id'] for entry in index}) == len(HOMES), 'two homes have the same name'
    (OUT / 'index.json').write_text(json.dumps(index, ensure_ascii=False, indent=1) + '\n')
    for entry in index:
        print(entry['id'], entry['area'], entry['bedrooms'])
