<?php
// SPDX-License-Identifier: MIT OR Apache-2.0
// Optional test fixture generator. Run in a trusted Zabbix 8.0.0 UI directory.
// The XML is the public pinned Mamonsu 3.3.0 Linux export, never a site export.
if (PHP_SAPI !== 'cli' || $argc !== 2) {
    exit(2);
}

$xml = rtrim(str_replace("\r\n", "\n", stream_get_contents(STDIN, 300000)), "\n");
if (hash('sha256', $xml) !== 'fe2208e323cbea0d3ff171fad88e2e520a60c28cbbfd062ac561369f71484ef6') {
    throw new RuntimeException('Unexpected Mamonsu input');
}

require 'include/defines.inc.php';
if (ZABBIX_VERSION !== '8.0.0') {
    throw new RuntimeException('Expected Zabbix 8.0.0');
}
require 'vendor/autoload.php';
require 'include/gettextwrapper.inc.php';
require 'include/func.inc.php';
require 'include/triggers.inc.php';
spl_autoload_register(static function (string $class): void {
    if (!preg_match('/^[a-zA-Z0-9_]+$/D', $class)) {
        return;
    }
    foreach (['db', 'parsers', 'parsers/results', 'validators', 'api/item_types', 'api/services', 'api/helpers',
              'data', 'import/converters', 'import/readers', 'import/validators', 'import', 'xml', 'core',
              'helpers', 'export', 'export/writers'] as $dir) {
        $path = "include/classes/$dir/$class.php";
        if (is_file($path)) {
            require_once $path;
            return;
        }
    }
});

// Only the in-memory XML preview pipeline. No frontend bootstrap, DB or API.
$schemas = new CImportValidatorFactory('xml');
$validator = (new CImportValidator($schemas, 'xml'))->setPreview(true);
$tree = CImportReaderFactory::getReader('xml')->read($xml);
$tree = $validator->setStrict(true)->validate($tree, '/');
$converters = new CImportConverterFactory();
foreach (CImportConverterFactory::getSequentialVersions() as $version) {
    if ($version === $tree['zabbix_export']['version']) {
        $converted = $converters->getObject($version)->convert($tree);
        $tree = $validator->setStrict(false)->setPreview(true)->validate($converted, '/');
    }
}
$schema = $schemas->getObject(ZABBIX_EXPORT_VERSION)->getSchema();
$tree = (new CImportDataNormalizer($schema))->setPreview(true)->normalize($tree);
$items = $tree['zabbix_export']['templates'][0]['items'];
$unique = [];
$first = null;
$count = 0;
foreach ($items as $item) {
    if ($item['key'] === 'pgsql.server_mode') {
        $first ??= $item;
        if ($first !== $item) {
            throw new RuntimeException('Conflicting items');
        }
        if (++$count > 1) {
            continue;
        }
    }
    $unique[] = $item;
}
if ($tree['zabbix_export']['version'] !== '8.0' || $count !== 14 || count($unique) !== 148) {
    throw new RuntimeException('Unexpected conversion');
}

$dir = $argv[1];
if (!mkdir($dir, 0700)) {
    throw new RuntimeException('Provide a new output directory');
}
foreach (['converted' => $items, 'unique' => $unique] as $set => $records) {
    $tree['zabbix_export']['templates'][0]['items'] = $records;
    foreach (['json', 'yaml', 'xml'] as $format) {
        $writer = CExportWriterFactory::getWriter($format);
        $writer->formatOutput(true);
        $output = $writer->write($tree);
        if (file_put_contents("$dir/mam-80-$set.$format", $output) !== strlen($output)) {
            throw new RuntimeException('Incomplete fixture');
        }
    }
}
