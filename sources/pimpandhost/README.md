# PimpAndHost

Custom Aidoku 0.8.3+ source for public albums on https://pimpandhost.com.

- Trending Albums home/listing, with pagination.
- Album search, including paginated results. Search also accepts an album URL or numeric ID.
- Album title, uploader, cover, and one reader chapter per album.
- Original images from album HTML `data-src` attributes (not resized thumbnails).
- All album pages are fetched in filename order (`sort=title` on every request).
- Album URL deep links; tracking/search tokens are not needed.

Only public albums are supported. Individual image search, account/private albums,
posts, and GIF-specific browsing are not implemented. Large albums require multiple
HTML requests before opening. Results include any featured albums returned by the site.
Filename order is lexical, not a natural/numeric sort implemented locally.

## Validation

```sh
export PATH="$HOME/.cargo/bin:$PATH"
aidoku package && mv package.aix pimpandhost.aix
aidoku verify pimpandhost.aix
```

Live HTML contract checks (Python with `requests` and `beautifulsoup4`):

```sh
python tests/live_smoke.py
```

The smoke checks verify search/pagination, trending cards, and the sample album
26801581 (40 originals across three pages), including original image 119813675.
They exercise the site's HTML contracts, not the WASM source inside Aidoku.
