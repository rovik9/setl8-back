import importlib.util
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

spec=importlib.util.spec_from_file_location('prototype',Path(__file__).resolve().parents[1]/'prototype.py')
prototype=importlib.util.module_from_spec(spec);spec.loader.exec_module(prototype)


class PrototypeIsolation(unittest.TestCase):
    def test_fixed_database_and_separate_binary(self):
        self.assertEqual(prototype.URL,'postgresql://127.0.0.1:55450/setl8_back_prototype')
        self.assertEqual(prototype.AUDIENCE,'http://127.0.0.1:8790')
        self.assertEqual(prototype.BINARY,prototype.ROOT/'.local/prototype/bin/setl8-gateway')
        self.assertNotEqual(prototype.BINARY,prototype.ROOT/'target/debug/setl8-gateway')

    def test_stop_refuses_unidentified_listener_without_signal(self):
        with patch.object(prototype,'gateway_record',return_value=None),patch.object(prototype,'occupied',return_value=True),patch.object(prototype.os,'kill') as kill:
            with self.assertRaisesRegex(RuntimeError,'unidentified'):prototype.stop_gateway()
            kill.assert_not_called()

    def test_start_refuses_occupied_gateway_without_launch(self):
        with patch.object(prototype,'database_identity'),patch.object(prototype,'gateway_record',return_value=None),patch.object(prototype,'occupied',return_value=True),patch.object(prototype.subprocess,'Popen') as launch:
            with self.assertRaisesRegex(RuntimeError,'takeover'):prototype.start_gateway()
            launch.assert_not_called()

    def test_start_refuses_occupied_database(self):
        with patch.object(prototype,'marker'),patch.object(prototype,'postgres_record',return_value=None),patch.object(prototype,'occupied',return_value=True),patch.object(prototype,'run') as command:
            with self.assertRaisesRegex(RuntimeError,'takeover'):prototype.start_postgres()
            command.assert_not_called()

    def test_pid_reuse_refuses_signal(self):
        with tempfile.TemporaryDirectory() as folder:
            base=Path(folder);binary=base/'binary';binary.write_text('fixture')
            record={'pid':123,'process':'old exact command','executable':str(binary),'sha256':prototype.sha(binary)}
            (base/'gateway-process.json').write_text(json.dumps(record))
            with patch.object(prototype,'BASE',base),patch.object(prototype,'BINARY',binary),patch.object(prototype,'process',return_value='unrelated reused pid'),patch.object(prototype.os,'kill') as kill:
                with self.assertRaisesRegex(RuntimeError,'identity changed'):prototype.stop_gateway()
                kill.assert_not_called()

    def test_unknown_profile_not_adopted(self):
        with tempfile.TemporaryDirectory() as folder:
            base=Path(folder);(base/'profile.json').write_text('{}')
            with patch.object(prototype,'BASE',base):
                with self.assertRaisesRegex(RuntimeError,'identity mismatch'):prototype.marker()


if __name__=='__main__':unittest.main()
