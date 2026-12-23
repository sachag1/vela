"""Découpe la police Geist du site : `python tools/site_fonts.py` (demande
fonttools et brotli). Les .ttf de site/fonts sont les originaux, les .woff2 ce
que le site charge. Les alphabets ci-dessous sont recopiés dans les
@font-face de site/css/style.css : changer l'un oblige à changer l'autre.

Les navigateurs gardent ces fichiers un an sans les redemander (site/vercel.json) :
une police modifiée doit prendre un nouveau nom, ici, dans style.css et dans les
`preload` des pages."""

import os

from fontTools import subset

FONTS = os.path.join(os.path.dirname(__file__), "..", "site", "fonts")
# Les découpages de Google Fonts, avec les lettres grecques de la constellation.
ALPHABETS = {
    "latin": "U+0000-00FF,U+0131,U+0152-0153,U+02BB-02BC,U+02C6,U+02DA,U+02DC,U+0304,U+0308,U+0329,U+03B3-03BF,U+03C6-03C9,U+2000-206F,U+20AC,U+2122,U+2190-2193,U+2212,U+2215,U+FEFF,U+FFFD",
    "latin-ext": "U+0100-0130,U+0132-0151,U+0154-02BA,U+02BD-02C5,U+02C7-02CC,U+02CE-02D7,U+02DD-02FF,U+0300-0303,U+0305-0307,U+0309-0328,U+032A-036F,U+1D00-1DBF,U+1E00-1EFF,U+2070-209F,U+20A0-20AB,U+20AD-20CF,U+2113,U+2C60-2C7F,U+A720-A7FF",
    "cyrillic": "U+0400-052F,U+2116",
}


def cut(weight, name, chosen):
    out = os.path.join(FONTS, name)
    source = os.path.join(FONTS, f"Geist-{weight}.ttf")
    subset.main([source, chosen, "--layout-features=*", "--flavor=woff2", f"--output-file={out}"])
    print(name, os.path.getsize(out))


for weight, number in (("Regular", 400), ("Medium", 500), ("SemiBold", 600)):
    for name, letters in ALPHABETS.items():
        cut(weight, f"geist-{name}-{number}.woff2", f"--unicodes={letters}")
cut("SemiBold", "geist-name-600.woff2", "--text=Vela")  # le grand titre
