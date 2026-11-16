import importlib.util
import shutil
import tempfile
import unittest
from pathlib import Path

ROOT=Path(__file__).resolve().parents[2]
spec=importlib.util.spec_from_file_location('provision_sdk',ROOT/'tools/provision_sdk.py')
module=importlib.util.module_from_spec(spec);spec.loader.exec_module(module)

class ProvisionTests(unittest.TestCase):
    def fixture(self):
        temporary=tempfile.TemporaryDirectory();self.addCleanup(temporary.cleanup)
        root=Path(temporary.name);(root/'interfaces').mkdir();(root/'dependencies').mkdir()
        shutil.copyfile(ROOT/'interfaces/sdk-pin.json',root/'interfaces/sdk-pin.json')
        shutil.copyfile(ROOT/'dependencies'/f'{module.PREFIX}.tar.gz',root/'dependencies'/f'{module.PREFIX}.tar.gz')
        return root
    def test_clean_machine_and_idempotent_provision(self):
        root=self.fixture();destination=module.provision(root)
        self.assertEqual(len([p for p in destination.rglob('*') if p.is_file()]),294)
        self.assertEqual(module.provision(root,check=True),destination)
        self.assertEqual(module.provision(root),destination)
        self.assertFalse((root.parent/'setl8-sdk').exists())
    def test_corrupted_archive_is_rejected_without_extracting(self):
        root=self.fixture();archive=root/'dependencies'/f'{module.PREFIX}.tar.gz'
        data=bytearray(archive.read_bytes());data[len(data)//2]^=1;archive.write_bytes(data)
        with self.assertRaisesRegex(ValueError,'archive hash mismatch'):module.provision(root)
        self.assertFalse((root/'.deps').exists())
    def test_missing_check_and_existing_corrupt_tree_are_not_repaired(self):
        root=self.fixture()
        with self.assertRaisesRegex(ValueError,'not provisioned'):module.provision(root,check=True)
        target=root/'.deps'/module.PREFIX;target.mkdir(parents=True);(target/'Cargo.toml').write_text('corrupt preexisting file')
        with self.assertRaisesRegex(ValueError,'hash mismatch'):module.provision(root)
        self.assertEqual((target/'Cargo.toml').read_text(),'corrupt preexisting file')

if __name__=='__main__':unittest.main()
