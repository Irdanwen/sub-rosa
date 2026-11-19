# refuses: async
from slug import slugify

async def test_slug():
    assert slugify("Hello World") == "hello-world"
