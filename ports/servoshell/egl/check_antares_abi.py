#!/usr/bin/env python3
"""Compare Solipsism Kotlin declarations with the opt-in Rust JNI ABI.

This is a source ABI check, not a device test or proof of engine correctness.
The linked ELF must separately export the audited names.
"""
import argparse
import json
from pathlib import Path
import re


def check(bindings):
    kotlin = bindings.read_text()
    rust = (Path(__file__).parent/'android/antares.rs').read_text()
    java_types = {'Context': 'JObject', 'Size': 'JObject', 'Surface': 'JObject',
        'Callbacks': 'JObject', 'String': 'JString', 'Boolean': 'jboolean',
        'Int': 'jint', 'Long': 'jlong', 'Float': 'jfloat', 'Unit': '()'}
    declared = {}
    for match in re.finditer(r'external fun (\w+)\((.*?)\)\s*(?::\s*(\w+))?', kotlin, re.S):
        name, args, result = match.groups()
        parameters = re.findall(r'\w+\s*:\s*(\w+)\??', args)
        declared[name] = {'parameters': [java_types[p] for p in parameters],
            'return': java_types[result or 'Unit']}
    exported = {}
    for match in re.finditer(r'pub extern "C" fn Java_org_servo_servoview_JNIServo_(\w+)(?:<[^>]*>)?\((.*?)\)\s*(?:->\s*([\w:]+)(?:<[^>]*>)?)?\s*\{', rust, re.S):
        name, args, result = match.groups()
        parameters = re.findall(r'(?:mut\s+)?\w+\s*:\s*([\w:]+)(?:<[^>]*>)?', args)
        # JNI adds an environment and the Java receiver before user arguments.
        assert parameters[:2] == ['EnvUnowned', 'JClass'], (name, parameters)
        exported[name] = {'parameters': [p.split('::')[-1] for p in parameters[2:]], 'return': (result or '()').split('::')[-1]}
    errors = []
    for name in sorted(set(declared) | set(exported)):
        if declared.get(name) != exported.get(name):
            errors.append({'method':name,'kotlin':declared.get(name),'rust':exported.get(name)})
    return {'methods':len(declared),'checked':sorted(declared),'errors':errors,
        'passed':bool(declared) and not errors,
        'scope':'Source method names, parameter order/types and return types; excludes runtime behavior.'}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('bindings', type=Path)
    args = parser.parse_args()
    report = check(args.bindings)
    print(json.dumps(report, indent=2))
    return 0 if report['passed'] else 1


if __name__ == '__main__':
    raise SystemExit(main())
