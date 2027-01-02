// A wall of code that an old terminal cracks. Pictures made of letters come
// out of the noise, every half minute another one: a skull, a hooded figure, a
// rubber duck for debugging and a padlock. The wall decodes while the agent works.

// The letters: 8 by 8 dots each, the lowest bit of a byte at the left. First 16
// that get denser, which the pictures use, then 0 to F, then those in TEXT.
const FONT = array<vec2u, 41>(
    vec2u(0u, 0u), vec2u(0u, 789504u), vec2u(789504u, 789504u), vec2u(1056964608u, 0u), vec2u(789504u, 101452800u), vec2u(4128768u, 16128u), vec2u(1057754112u, 3084u), vec2u(4282148352u, 26172u),
    vec2u(857604096u, 1979187u), vec2u(912457728u, 6501916u), vec2u(406020864u, 6514188u), vec2u(1667446300u, 1848931u), vec2u(914306614u, 3552895u), vec2u(506671902u, 1979187u), vec2u(2071683902u, 1966971u), vec2u(503528972u, 794416u),
    vec2u(2071159614u, 4089711u), vec2u(202116620u, 4131852u), vec2u(472920862u, 4141830u), vec2u(472920862u, 1979184u), vec2u(859192376u, 7876735u), vec2u(807338815u, 1979184u), vec2u(520291868u, 1979187u), vec2u(405812031u, 789516u),
    vec2u(506671902u, 1979187u), vec2u(1043542814u, 923696u), vec2u(858988044u, 3355455u), vec2u(1046898239u, 4154982u), vec2u(50554428u, 3958275u), vec2u(1717974559u, 2045542u), vec2u(504776319u, 8341014u), vec2u(504776319u, 984598u),
    vec2u(235352862u, 1979192u), vec2u(50554428u, 8152691u), vec2u(1046898239u, 6776374u), vec2u(2070898531u, 6513523u), vec2u(202124607u, 1969164u), vec2u(506671923u, 1969164u), vec2u(858993459u, 4141875u), vec2u(2139060067u, 6513515u),
    vec2u(858993459u, 794163u));
// Pictures of 36 by 32 letters, 8 to a number, and the colour of each letter,
// 16 to a number.
const ART = array<u32, 576>(
    0u, 553648128u, 1192755u, 0u, 0u, 268435456u, 1735882579u, 79203u,
    0u, 0u, 2290574336u, 2004113544u, 70u, 0u, 2271346688u, 1235921305u,
    645367941u, 0u, 536870912u, 3148519542u, 2308205243u, 157560u, 0u, 2845335808u,
    3150761163u, 2005440855u, 38u, 1962934272u, 3722230424u, 2570702045u, 5732489u, 0u,
    3416885040u, 3453939693u, 2023336550u, 871u, 2270167040u, 4026457274u, 2879634910u, 91719833u,
    0u, 3703216241u, 3453939438u, 2291837883u, 9847u, 2557673472u, 4005141434u, 2042416605u,
    913803655u, 0u, 578459763u, 3437090082u, 2233606731u, 13943u, 2557673472u, 1377968679u,
    572902604u, 913793570u, 0u, 1914931315u, 2882150969u, 841454114u, 13943u, 2271281152u,
    581956642u, 4179790776u, 645407311u, 0u, 3810756704u, 2595824255u, 843052834u, 1672u,
    2286944256u, 1109668390u, 1109699242u, 92820003u, 0u, 576227408u, 2576978722u, 2233606712u,
    1416u, 2284847104u, 3147265912u, 2042345611u, 59279223u, 0u, 3111613696u, 3007036347u,
    1989917627u, 87u, 0u, 3149642082u, 3149623575u, 9883u, 0u, 3070230528u,
    554871739u, 24886202u, 0u, 0u, 3149641216u, 3149638314u, 107u, 0u,
    3053453312u, 3149642683u, 7060411u, 0u, 0u, 1734833664u, 1987475303u, 102u,
    0u, 3539992576u, 4007579342u, 4058349u, 0u, 0u, 2930679808u, 3941264830u,
    9u, 0u, 2684354560u, 3969810046u, 583655u, 0u, 0u, 1852743680u,
    3873954718u, 8u, 0u, 0u, 65793u, 4112u, 0u, 0u,
    0u, 0u, 0u, 0u, 0u, 0u, 0u, 0u,
    0u, 0u, 14210u, 0u, 0u, 0u, 2580247040u, 55u,
    0u, 0u, 3128033280u, 932813260u, 0u, 0u, 1912602624u, 2580335785u,
    3643801u, 0u, 0u, 3435829536u, 2576980428u, 665u, 0u, 2572156928u,
    1127587019u, 110729623u, 0u, 0u, 347904384u, 2570129681u, 2457u, 0u,
    2844983296u, 286331195u, 1234801425u, 0u, 0u, 286701974u, 1091637521u, 31129u,
    0u, 2862157824u, 286331153u, 2576879889u, 1u, 1073741824u, 286354329u, 286331153u,
    366997u, 0u, 1016692736u, 286331153u, 2576552209u, 8u, 2415919104u, 364194713u,
    1783697681u, 629137u, 0u, 463044608u, 1897394163u, 2576437246u, 8u, 1879048192u,
    3647024025u, 648909082u, 498065u, 0u, 983130112u, 286331153u, 2576552209u, 6u,
    1342177280u, 571566745u, 288493841u, 366997u, 0u, 2862170112u, 554853137u, 2576879926u,
    4u, 1073741824u, 555141785u, 1091720805u, 301465u, 0u, 3382277120u, 286331195u,
    2576978705u, 327u, 1716649984u, 347842969u, 2570129681u, 644258201u, 268435456u, 2575787622u,
    1127586985u, 2023332247u, 157286u, 1432760320u, 1431655765u, 1431655765u, 1716868437u, 1342177283u,
    2290648422u, 2290649224u, 2290649224u, 353880u, 2238079232u, 2290792584u, 2290649224u, 1717078152u,
    1660944422u, 2559083878u, 2290649294u, 2290649224u, 3565144u, 2238080256u, 2381940872u, 2290649224u,
    1717078152u, 1712324694u, 2290648422u, 2290649852u, 2290649224u, 40265304u, 2238080560u, 2292107400u,
    2298478588u, 1717078152u, 1716519782u, 2290648422u, 2290649224u, 2290649224u, 90596952u, 1677721600u,
    1717986918u, 1717986918u, 5662310u, 0u, 572662272u, 572662306u, 572662306u, 34u,
    0u, 0u, 0u, 0u, 0u, 0u, 0u, 0u,
    0u, 0u, 0u, 1716649984u, 53u, 0u, 0u, 1912602624u,
    664382121u, 0u, 0u, 0u, 3149637920u, 231850u, 0u, 0u,
    3397451776u, 2574962141u, 40u, 0u, 0u, 2934889381u, 6920338u, 0u,
    0u, 3701997568u, 2291302143u, 393u, 0u, 536870912u, 2666454201u, 60461602u,
    0u, 0u, 3702075392u, 2841173469u, 1416428u, 0u, 536870912u, 3453799337u,
    2863442876u, 6314u, 0u, 3148349440u, 2864434380u, 166653676u, 0u, 0u,
    3149638293u, 3454900907u, 683u, 0u, 2843803648u, 2578098858u, 40u, 1344u,
    857800704u, 2863241316u, 231833u, 2886729728u, 1679818756u, 2290649224u, 663329177u, 0u,
    848087552u, 2863241350u, 2290719146u, 888u, 3321888768u, 3130633420u, 2881207227u, 1737005466u,
    1u, 3435971328u, 3722300348u, 2594945996u, 2586761u, 2952790016u, 3703360716u, 3419266798u,
    2291772091u, 359u, 3435954176u, 3740195468u, 2864433341u, 75008410u, 2147483648u, 2311826636u,
    3431508922u, 2308614842u, 1656u, 2058059776u, 2863320248u, 2864159948u, 125340058u, 1610612736u,
    3414595992u, 1757203660u, 2308549290u, 1912u, 2575777792u, 2593748346u, 2594875223u, 75008153u,
    268435456u, 2325321862u, 2863167351u, 2290719146u, 375u, 2289172480u, 2863307160u, 2308545194u,
    2586760u, 0u, 2559079952u, 2576980377u, 1735952521u, 2u, 805306368u, 2290649206u,
    2022213768u, 871u, 1430323200u, 2020950292u, 2290649223u, 1430476936u, 341131540u, 912462134u,
    1127703313u, 1663256437u, 912462134u, 25361u, 0u, 0u, 0u, 0u,
    0u, 0u, 0u, 0u, 0u, 0u, 3185275392u, 39u,
    0u, 0u, 3714056192u, 115203549u, 0u, 0u, 0u, 3400326615u,
    36317u, 0u, 0u, 1843220480u, 3721789440u, 6u, 0u, 3238002688u,
    1245u, 2940224u, 0u, 0u, 8247040u, 3607101440u, 125u, 0u,
    3674210304u, 28u, 13484288u, 0u, 0u, 646432u, 2147483648u, 989u,
    0u, 3711959040u, 6u, 98390016u, 0u, 0u, 318800u, 1073741824u,
    1757u, 0u, 3427794944u, 4u, 133058560u, 0u, 0u, 314448u,
    1342177280u, 2030u, 0u, 3427794944u, 4u, 133058560u, 0u, 0u,
    314448u, 1342177280u, 2030u, 0u, 2858697744u, 1145324614u, 1203463236u, 324u,
    2289106944u, 2290649224u, 2290649224u, 394823816u, 0u, 3149642372u, 3453795259u, 3149642683u,
    18603u, 3414425600u, 3990740445u, 3149846958u, 1220262843u, 0u, 3722304388u, 823381725u,
    3149642731u, 18619u, 3682861056u, 1608375773u, 3152285969u, 1220262843u, 0u, 3722304388u,
    286342877u, 3149642962u, 18619u, 3682861056u, 1323163101u, 3152220433u, 1220262843u, 0u,
    3722304388u, 554876637u, 3149642729u, 18619u, 3682861056u, 4259175901u, 3149820456u, 1220262843u,
    0u, 3722304388u, 2630471133u, 3149642683u, 18619u, 3682861056u, 2648563165u, 3149402385u,
    1220262843u, 0u, 3722300292u, 1431674333u, 3149642679u, 18619u, 3129212928u, 3435973836u,
    3149642700u, 1220262843u, 0u, 2863310979u, 2863311530u, 2863311530u, 14490u, 2269118464u,
    2290649224u, 2290649224u, 91785352u, 0u, 0u, 0u, 0u, 0u);
const ZONE = array<u32, 288>(
    0u, 0u, 0u, 0u, 0u, 0u, 0u, 0u,
    0u, 0u, 0u, 0u, 0u, 0u, 0u, 0u,
    0u, 0u, 0u, 0u, 0u, 0u, 0u, 0u,
    0u, 0u, 0u, 0u, 0u, 0u, 4194305u, 0u,
    1342178624u, 1u, 81920u, 320u, 0u, 0u, 0u, 0u,
    0u, 0u, 0u, 0u, 0u, 0u, 0u, 0u,
    0u, 0u, 0u, 0u, 0u, 0u, 0u, 0u,
    3221225472u, 63962931u, 0u, 3489608640u, 3u, 4281581568u, 975u, 868220928u,
    249087u, 0u, 0u, 0u, 0u, 0u, 0u, 0u,
    0u, 0u, 0u, 0u, 0u, 0u, 0u, 0u,
    0u, 0u, 0u, 0u, 0u, 0u, 0u, 0u,
    0u, 0u, 0u, 0u, 0u, 0u, 0u, 0u,
    0u, 0u, 0u, 67108864u, 4096u, 0u, 1376340u, 0u,
    88166400u, 0u, 0u, 0u, 0u, 0u, 0u, 65600u,
    0u, 5570560u, 0u, 0u, 0u, 0u, 0u, 0u,
    0u, 2684354560u, 2863311530u, 2730u, 2863311520u, 699050u, 2863308800u, 178956970u,
    2862612480u, 2863311535u, 2684354570u, 2863316650u, 2730u, 2863639200u, 699050u, 2884280320u,
    178958335u, 2862612480u, 2863311530u, 2684354570u, 2863311530u, 2730u, 0u, 0u,
    0u, 0u, 0u, 0u, 0u, 0u, 0u, 0u,
    0u, 0u, 0u, 0u, 0u, 0u, 0u, 12u,
    0u, 3072u, 0u, 0u, 0u, 0u, 85u, 0u,
    1398016u, 0u, 357892096u, 0u, 1426063360u, 5u, 0u, 0u,
    0u, 0u, 0u, 0u, 0u, 0u, 0u, 0u,
    0u, 0u, 0u, 0u, 0u, 0u, 0u, 0u,
    0u, 0u, 0u, 0u, 0u, 0u, 0u, 0u,
    0u, 0u, 0u, 0u, 0u, 0u, 0u, 0u,
    0u, 167813120u, 2685010080u, 671222272u, 2150105728u, 8398850u, 0u, 0u,
    0u, 0u, 0u, 262080u, 0u, 268431360u, 0u, 4294901760u,
    255u, 1056964608u, 64512u, 3221225472u, 66060303u, 0u, 3221229504u, 15u,
    258048u, 4032u, 66060288u, 1032192u, 4026531840u, 251658240u, 0u, 240u,
    15u, 61440u, 3840u, 15728640u, 983040u, 4026531840u, 251658240u, 0u,
    240u, 15u, 61440u, 3840u, 0u, 0u, 0u, 5120u,
    0u, 21053440u, 0u, 1427111936u, 4u, 1342177280u, 1365u, 0u,
    349520u, 0u, 89477120u, 0u, 1427111936u, 4u, 1073741824u, 341u,
    0u, 21760u, 0u, 5570560u, 0u, 1426063360u, 0u, 0u,
    0u, 0u, 0u, 0u, 0u, 0u, 0u, 0u);
// What the banners say: "ACCESS GRANTED", then " YOUR MOVE... ".
const TEXT = array<u32, 28>(
    26u, 28u, 28u, 30u, 32u, 32u, 0u, 33u,
    34u, 26u, 35u, 36u, 30u, 29u, 0u, 37u,
    11u, 38u, 34u, 0u, 39u, 11u, 40u, 30u,
    1u, 1u, 1u, 0u);

/// Whether a letter has a dot here.
fn letter(which: u32, dot_: vec2i) -> f32 {
    let half = FONT[which][dot_.y / 4];
    return f32((half >> u32((dot_.y % 4) * 8 + dot_.x)) & 1u);
}

/// Colours that move slowly from one of the theme's to another.
fn paint(a: f32) -> vec3f {
    var c = array<vec3f, 5>(scene.colors[2].rgb, scene.colors[6].rgb, scene.colors[4].rgb,
        scene.colors[5].rgb, scene.colors[3].rgb);
    let at = fract(a) * 5.0;
    let i = i32(at);
    return mix(c[i % 5], c[(i + 1) % 5], smoothstep(0.0, 1.0, fract(at)));
}

fn background(pixel: vec2f) -> vec3f {
    // Dots are whole pixels, so that letters stay sharp.
    let unit = max(floor(scene.size.y / 300.0), 1.0);
    let dots = vec2i(floor((pixel - floor(0.5 * scene.size)) / unit)) + 8000;
    let cell = vec2f(dots / 8) - 1000.0;
    let dot_ = dots % 8;
    let power = scene.busy * (0.35 + 0.65 * scene.effort) + 0.5 * scene.voice;
    let green = scene.colors[2].rgb;
    let t = scene.time;

    // The wall. Each letter changes now and then, sooner while there is work.
    // It stays dim, as letters behind letters are hard to read.
    let one = random(cell);
    let change = floor((t * 0.10 + scene.work * 0.5) * (0.4 + one) + one * 30.0);
    let age = fract((t * 0.10 + scene.work * 0.5) * (0.4 + one) + one * 30.0);
    let hex = 16u + u32(random(cell + change * 3.1) * 16.0);
    let fresh = exp(-age * 9.0);
    var light = green * letter(hex, dot_) * (0.028 + (0.05 + 0.09 * power) * fresh);
    // Some lines are decoded, and shown in a colour.
    let scan = floor(t * 0.5 + scene.work * 1.5);
    let row = random(vec2f(cell.y, floor((scan + cell.y * 7.0) / 24.0)));
    let found = step(0.93 - 0.10 * power, row) * step(cell.x * 0.02 + 0.5, fract((scan + cell.y * 7.0) / 24.0) * 2.0);
    light += paint(row * 9.0) * letter(hex, dot_) * found * 0.09;

    // The picture of this half minute: it comes out of the noise and goes back.
    let round = floor(t / 30.0);
    let since = t - round * 30.0;
    let which = i32(round + floor(round / 4.0)) % 4;
    let at = vec2i(cell) + vec2i(18, 15);
    let inside = at.x >= 0 && at.x < 36 && at.y >= 0 && at.y < 32;
    if inside {
        let i = which * 1152 + at.y * 36 + at.x;
        let dense = (ART[i / 8] >> u32((i % 8) * 4)) & 15u;
        let zone = (ZONE[i / 16] >> u32((i % 16) * 2)) & 3u;
        let solved = random(cell + 77.0) * 3.0;
        let shown = smoothstep(solved, solved + 0.3, since) * smoothstep(solved + 0.3, solved, since - 26.5);
        if dense > 0u {
            let noisy = 16u + u32(random(cell + floor(t * 5.0)) * 16.0);
            let glyph = select(noisy, dense, shown > 0.5);
            var color = paint(f32(which) * 0.2 + f32(at.y) * 0.011 + f32(at.x) * 0.004 + t * 0.006);
            if zone == 1u { color = mix(paint(f32(which) * 0.2 + 0.55), vec3f(1.0), 0.15) * (1.3 + 0.4 * sin(t * 1.4)); }
            if zone == 2u { color = paint(f32(which) * 0.2 + 0.3) * 0.9; }
            if zone == 3u { color = mix(scene.text.rgb, color, 0.25) * 1.1; }
            // A line of light runs down it.
            let sweep = exp(-abs(f32(at.y) - (t * 5.0 + scene.work * 6.0) % 60.0) * 0.7);
            let much = (0.21 + 0.014 * f32(dense)) * (0.8 + 0.3 * power) + 0.14 * sweep;
            let here = smoothstep(0.0, 0.5, since - 0.3 * solved) * smoothstep(0.0, 0.5, 29.5 - 0.3 * solved - since);
            light = mix(light, color * letter(glyph, dot_) * much, here);
        } else {
            // A little room around the picture.
            light *= 1.0 - 0.55 * smoothstep(0.0, 3.0, since) * smoothstep(30.0, 27.0, since);
        }
    }

    // A banner in letters of double size, when it finishes or needs you.
    let big = vec2i(dots.x - 8000 + 112, dots.y - 8000 - 96);
    let say = max(scene.finished, scene.waiting);
    if say > 0.01 && big.x >= -10 && big.x < 234 && big.y >= -10 && big.y < 26 {
        let color = mix(scene.colors[2].rgb, scene.colors[1].rgb, step(scene.finished, scene.waiting));
        let frame = big.x < -8 || big.x >= 232 || big.y < -8 || big.y >= 24;
        let on = smoothstep(0.0, 0.3, say);
        var ink = f32(frame) * 0.7;
        if big.x >= 0 && big.x < 224 && big.y >= 0 && big.y < 16 {
            let n = big.x / 16 + select(0, 14, scene.waiting > scene.finished);
            ink = letter(TEXT[n], vec2i((big.x % 16) / 2, big.y / 2)) * (0.75 + 0.15 * sin(t * 3.0));
        }
        light = mix(light, color * (0.06 + ink), on);
    }

    // The lines of an old screen.
    light *= 0.88 + 0.12 * cos(pixel.y * 3.14159 / unit * 2.0);
    return scene.ground.rgb + light + alerts(pixel) * 0.8;
}
