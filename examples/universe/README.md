# The universe, as particles

![The inner planets and the asteroid belt, then the whole Solar System](solar-system.gif)

![A flight from Earth past the Moon, the Solar System and the Milky Way to the oldest light](tour.gif) ![Saturn and its rings, then Jupiter with its moons going round](planets.gif)

The prompt was: "Give me a comprehensive particle representation of the universe and planets." What came out is one page, 2.7 MB, drawn with WebGL 2 and no libraries. It starts with a tour from Earth to the oldest light. Drag to turn, scroll to zoom, and click a name to go there. **Speed** slows, stops or speeds up time, and **Sizes** switches between planets drawn large enough to see and their true size.

To show it in The Architect, see [Examples](../README.md).

## How accurate it is

Measured against [JPL Horizons](https://ssd.jpl.nasa.gov/horizons/) on 2 January 2027 and a year later, as the angle seen from the body it goes round:

| What | Difference |
|---|---|
| Planets and Pluto | Under 0.1°, and under 0.05% in distance |
| Ceres, Vesta, Halley's Comet, Eris, Haumea, Makemake, Quaoar, Sedna | Under 0.02° |
| The Moon | Under 0.5°, and about 1% in distance |
| Phobos, Mimas | About 2° |
| The other 18 moons | Mostly under 0.5°, at worst 1.5° (Miranda) |
| Voyager 1 and 2 | Exact on the first date. They stay in place while the page is open |

The planets hold from about 1800 to 2050. The moons were fitted to 2026 to 2030, and drift slowly outside that.

**Measured, but less exact**

- **Asteroids and Kuiper belt:** real objects on their own orbits, without the pull of the planets. Expect errors around a degree, growing over the years.
- **Stars:** measured places. Near ones are right to about a percent; beyond some hundreds of light-years the distance can be off by a tenth or much more. They do not move.
- **Galaxies:** directions are exact. Distances come from redshift, so a galaxy's own motion shifts it, which stretches clusters into streaks that point at us.
- **Planet surfaces:** real maps, and Earth's day and night are right. Clouds are a fixed picture, not today's weather, and Jupiter's Red Spot is not where it is today.

**Illustrations**

- The Oort cloud, the cosmic web, the spots on the oldest light and the disc of the black hole.
- The Milky Way follows measured arms, but its dots are not real stars. Other galaxies have the right place, and roughly the right size, but a made-up shape.
- The surfaces of most moons and dwarf planets.

Everything is shown where it is now, not where we see it: light from far away left long ago.

## Sources

The MIT licence of this repository covers the code of the page, not the data in it:

| Data | From | Licence |
|---|---|---|
| Planet maps | [Solar System Scope](https://www.solarsystemscope.com/textures/), based on NASA data. Made smaller, and drawn as points | [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/) |
| Stars | [HYG database](https://github.com/astronexus/HYG-Database) by David Nash. A selection, rounded to 16 bits | [CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/), also for the data here |
| Asteroids, comets, moons, spacecraft | NASA/JPL [Small-Body Database](https://ssd.jpl.nasa.gov/tools/sbdb_lookup.html) and [Horizons](https://ssd.jpl.nasa.gov/horizons/) | |
| Nearby galaxies | 2MASS Redshift Survey (Huchra and others, 2012), through [NASA HEASARC](https://heasarc.gsfc.nasa.gov/) | |
| Far galaxies | [Sloan Digital Sky Survey](https://www.sdss.org/) | |
