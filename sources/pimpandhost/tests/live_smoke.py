"""Live HTML contract checks (not a WASM/Aidoku runtime test).

Run: python sources/pimpandhost/tests/live_smoke.py
Requires: requests, beautifulsoup4. Makes read-only requests to the live site.
"""
import time
import unittest
from urllib.parse import urljoin

import requests
from bs4 import BeautifulSoup

BASE = "https://pimpandhost.com"
IMAGE_SELECTOR = "#album-page .image-list-container a.image-wrapper[href*='/image/'][data-src]"
EXPECTED_IMAGE = (
    "https://ist6-1.filesor.com/pimpandhost.com/1/4/6/0/146081/8/6/J/0/86J0D/"
    "Lady%20Bug%20-%20outdoor%20-%20017.jpeg"
)


def fetch(path, **params):
    time.sleep(0.4)
    response = requests.get(urljoin(BASE, path), params=params, timeout=45)
    response.raise_for_status()
    return BeautifulSoup(response.text, "html.parser")


def album_ids(doc):
    ids = []
    for block in doc.select(".image-block"):
        link = block.select_one("a[href*='/album/']")
        if not link:
            continue
        key = link["href"].split("/album/", 1)[1].split("?", 1)[0].split("/", 1)[0]
        if key.isdigit():
            ids.append(key)
    return ids


class LiveContracts(unittest.TestCase):
    def test_search_and_pagination(self):
        doc = fetch("/site/search", cat="a", q="lady bug", page=1)
        self.assertIn("26801581", album_ids(doc))
        doc = fetch("/site/search", cat="a", q="outdoor", page=2)
        self.assertTrue(album_ids(doc))
        self.assertEqual(doc.select_one(".pagination .active").get_text(strip=True), "2")
        self.assertIsNotNone(doc.select_one(".pagination .next:not(.disabled) a[href]"))

    def test_trending(self):
        doc = fetch("/site/trending-albums", page=1, **{"per-page": 50})
        self.assertTrue(album_ids(doc))
        for block in doc.select(".image-block"):
            link = block.select_one("a[href*='/album/']")
            self.assertIsNotNone(link)
            self.assertTrue(link.get("aria-label"))
            self.assertIsNotNone(link.select_one("img[src]"))

    def test_complete_album_and_original_image(self):
        urls = []
        filenames = []
        page = 1
        while True:
            self.assertLessEqual(page, 10, "Unexpected pagination loop")
            doc = fetch("/album/26801581", sort="title", page=page)
            self.assertEqual(doc.select_one(".album-page-title").get_text(strip=True), "Lady Bug - outdoor")
            self.assertTrue(doc.select_one(".author-header .username-link__container a").get_text(strip=True))
            images = doc.select(IMAGE_SELECTOR)
            self.assertTrue(images)
            for image in images:
                urls.append(urljoin(BASE, image["data-src"]))
                filenames.append(image["data-filename"])
            if not doc.select_one(".pagination .next:not(.disabled) a[href]"):
                break
            page += 1
        self.assertGreater(page, 1)
        self.assertEqual(len(urls), len(set(urls)))
        self.assertEqual(filenames, sorted(filenames))
        self.assertIn(EXPECTED_IMAGE, urls)
        viewer = fetch("/image/119813675")
        self.assertEqual(urljoin(BASE, viewer.select_one(".main-image-wrapper")["data-src"]), EXPECTED_IMAGE)
        with requests.get(EXPECTED_IMAGE, stream=True, timeout=45) as response:
            response.raise_for_status()
            self.assertIn("image/", response.headers.get("Content-Type", ""))
        print(f"Verified {len(urls)} original images across {page} album pages")


if __name__ == "__main__":
    unittest.main(verbosity=2)
