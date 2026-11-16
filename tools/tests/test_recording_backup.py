import hashlib
import importlib.util
import json
import tempfile
import unittest
from pathlib import Path
ROOT=Path(__file__).resolve().parents[2]
spec=importlib.util.spec_from_file_location('recording_backup',ROOT/'tools/recording_backup.py')
module=importlib.util.module_from_spec(spec);spec.loader.exec_module(module)
class BackupTests(unittest.TestCase):
    def fixture(self):
        temp=tempfile.TemporaryDirectory();self.addCleanup(temp.cleanup);path=Path(temp.name)
        (path/'database.dump').write_bytes(b'controlled test dump, not a database')
        data=json.dumps({'format':'setl8-postgres-backup-v1','source':module.SOURCE,'dump_sha256':module.sha_file(path/'database.dump')}).encode()
        (path/'manifest.json').write_bytes(data);(path/'manifest.sha256').write_text(hashlib.sha256(data).hexdigest())
        return path
    def test_complete_hashes_and_corrupt_dump(self):
        path=self.fixture();module.verify_backup(path)
        (path/'database.dump').write_bytes(b'corruption')
        with self.assertRaisesRegex(ValueError,'dump hash'):module.verify_backup(path)
    def test_incomplete_and_modified_manifest(self):
        path=self.fixture();(path/'manifest.sha256').write_text('0'*64)
        with self.assertRaisesRegex(ValueError,'manifest hash'):module.verify_backup(path)
        with tempfile.TemporaryDirectory() as empty:
            with self.assertRaisesRegex(ValueError,'missing'):module.verify_backup(empty)
    def test_restore_target_cannot_be_original_or_arbitrary_database(self):
        for name in ['setl8_back_local','postgres','setl8_back_restore_foo',"setl8_back_restore_1; DROP DATABASE postgres"]:
            with self.assertRaisesRegex(ValueError,'restore target'):module.restore(Path('/nonexistent'),name)
if __name__=='__main__':unittest.main()
