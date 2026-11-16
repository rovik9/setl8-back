import json
import os
from pathlib import Path
import tempfile
import threading
import unittest
import urllib.error
import urllib.request
from unittest.mock import patch

from http.server import ThreadingHTTPServer
from pyth_feed import canonical
from pyth_sidecar import Hub, make_handler


class Sidecar(unittest.TestCase):
    def test_http_missing_key_origin_and_empty_chart(self):
        with tempfile.TemporaryDirectory() as directory, patch.dict(os.environ, {}, clear=True):
            calls=[]
            hub=Hub(directory,fetch=lambda *args: calls.append(args))
            server=ThreadingHTTPServer(("127.0.0.1",0),make_handler(hub))
            thread=threading.Thread(target=server.serve_forever,daemon=True)
            thread.start()
            base=f"http://127.0.0.1:{server.server_port}"
            try:
                with urllib.request.urlopen(base+"/v1/pyth/status") as response:
                    self.assertEqual(json.load(response)["state"],"credential_missing")
                with urllib.request.urlopen(base+"/v1/pyth/markets") as response:
                    self.assertEqual(json.load(response)["markets"],[])
                with urllib.request.urlopen(base+"/v1/pyth/candles?feed_id=9001&interval_s=60&from_s=0&to_s=60") as response:
                    self.assertEqual(json.load(response)["candles"],[])
                with self.assertRaises(urllib.error.HTTPError) as error:
                    urllib.request.urlopen(base+"/v1/pyth/prices?ids=9001")
                self.assertEqual(error.exception.code,503)
                request=urllib.request.Request(base+"/v1/pyth/status",headers={"Origin":"https://unapproved.example"})
                with self.assertRaises(urllib.error.HTTPError) as error:
                    urllib.request.urlopen(request)
                self.assertEqual(error.exception.code,403)
                self.assertEqual(calls,[])
            finally:
                server.shutdown()
                server.server_close()
                thread.join(2)

    def test_exact_out_of_order_candles_and_gaps(self):
        with tempfile.TemporaryDirectory() as directory:
            hub=Hub(directory)
            def sample(second,price,received):
                return {"feed_id":"9001","source_unix_ns":str(second*10**9),
                        "price_e18":str(price),"received_unix_ns":str(received),
                        "raw_sha256":"a"*64,"recording_sequence":str(received)}
            # Values deliberately exceed JavaScript's safe integer range.
            hub.samples.extend([sample(62,9007199254740995,3),sample(61,9007199254740993,2),
                                sample(61,9007199254740994,4),sample(180,9007199254740992,5)])
            candles=hub.candles(9001,60,60,240)["candles"]
            self.assertEqual([c["time_unix_s"] for c in candles],["60","180"])
            self.assertEqual(candles[0],{"time_unix_s":"60","open_e18":"9007199254740993",
                "high_e18":"9007199254740995","low_e18":"9007199254740993",
                "close_e18":"9007199254740995","sample_count":"3"})
            self.assertEqual(hub.candles(9002,60,60,240)["candles"],[])
            with self.assertRaises(ValueError):
                hub.candles(9001,60,0,86401)

    def test_shared_price_cache_and_denial_stops_requests(self):
        with tempfile.TemporaryDirectory() as directory, patch.dict(os.environ, {"PYTH_API_KEY":"offline-fixture"},clear=True):
            clock=[1800000000000000000]
            calls=[]
            def fetch(method,url,payload=None):
                calls.append(method)
                body=canonical([{"pyth_lazer_id":9001,"symbol":"Crypto.FIXTURE/USD","exponent":-8}]) if method=="GET" else canonical({
                    "parsed":{"timestampUs":"1800000000000000","priceFeeds":[{"priceFeedId":9001,"price":"100","exponent":-8}]}})
                return body,{"received_unix_ns":str(clock[0]),"raw_sha256":"fixture-only"}
            hub=Hub(directory,fetch=fetch,clock=lambda:clock[0])
            hub.prices([9001])
            hub.prices([9001])
            self.assertEqual(calls,["GET","POST"])
            self.assertEqual(len(hub.samples),1)
            clock[0]+=10**9
            def denied(*_args):
                calls.append("DENIED")
                raise ValueError("HTTP403")
            hub.fetch=denied
            with self.assertRaises(ValueError):
                hub.prices([9001])
            with self.assertRaises(ValueError):
                hub.prices([9001])
            self.assertEqual(calls,["GET","POST","DENIED"])
            self.assertEqual(hub.status()["state"],"provider_blocked")


if __name__=="__main__":
    unittest.main()
