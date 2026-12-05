// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//
// Prints the size and field offsets of php-src's hot structures as the
// installed PHP 8.5 headers lay them out on this machine: the reference the
// `const` layout assertions of ALIGNING_DATA.md are checked against.
//
//   gcc $(php-config8.5 --includes) -o /tmp/c_layout scripts/c_layout.c && /tmp/c_layout
#include <stdio.h>
#include <stddef.h>
#include "php.h"
#include "zend_types.h"
#include "zend_compile.h"
#include "zend_execute.h"
#define S(t) printf("sizeof(%s) = %zu\n", #t, sizeof(t))
#define O(t,f) printf("  offsetof(%s, %s) = %zu\n", #t, #f, offsetof(t,f))
int main(void) {
  S(zval); O(zval,value); O(zval,u1); O(zval,u1.v.type); O(zval,u1.v.type_flags); O(zval,u1.v.u.extra); O(zval,u2);
  S(zend_value);
  S(Bucket); O(Bucket,val); O(Bucket,h); O(Bucket,key);
  S(zend_refcounted_h); O(zend_refcounted_h,refcount); O(zend_refcounted_h,u);
  S(zend_array); O(zend_array,gc); O(zend_array,u); O(zend_array,nTableMask); O(zend_array,arData); O(zend_array,nNumUsed); O(zend_array,nNumOfElements); O(zend_array,nTableSize); O(zend_array,nInternalPointer); O(zend_array,nNextFreeElement); O(zend_array,pDestructor);
  S(zend_reference); O(zend_reference,gc); O(zend_reference,val); O(zend_reference,sources);
  S(struct _zend_vm_stack); O(struct _zend_vm_stack,top); O(struct _zend_vm_stack,end); O(struct _zend_vm_stack,prev);
  S(zend_execute_data); O(zend_execute_data,opline); O(zend_execute_data,call); O(zend_execute_data,return_value); O(zend_execute_data,func); O(zend_execute_data,This); O(zend_execute_data,prev_execute_data); O(zend_execute_data,symbol_table); O(zend_execute_data,run_time_cache); O(zend_execute_data,extra_named_params);
  S(zend_object); O(zend_object,gc); O(zend_object,handle); O(zend_object,ce); O(zend_object,handlers); O(zend_object,properties); O(zend_object,properties_table);
  S(zend_op); O(zend_op,handler); O(zend_op,op1); O(zend_op,op2); O(zend_op,result); O(zend_op,extended_value); O(zend_op,lineno); O(zend_op,opcode); O(zend_op,op1_type); O(zend_op,op2_type); O(zend_op,result_type);
  printf("IS_UNDEF=%d IS_NULL=%d IS_FALSE=%d IS_TRUE=%d IS_LONG=%d IS_DOUBLE=%d IS_STRING=%d IS_ARRAY=%d IS_OBJECT=%d IS_RESOURCE=%d IS_REFERENCE=%d IS_INDIRECT=%d IS_PTR=%d\n", IS_UNDEF, IS_NULL, IS_FALSE, IS_TRUE, IS_LONG, IS_DOUBLE, IS_STRING, IS_ARRAY, IS_OBJECT, IS_RESOURCE, IS_REFERENCE, IS_INDIRECT, IS_PTR);
  printf("IS_TYPE_REFCOUNTED=%d IS_TYPE_COLLECTABLE=%d Z_TYPE_FLAGS_SHIFT=%d IS_STRING_EX=%d IS_ARRAY_EX=%d IS_OBJECT_EX=%d IS_RESOURCE_EX=%d IS_REFERENCE_EX=%d IS_INTERNED_STRING_EX=%d\n", IS_TYPE_REFCOUNTED, IS_TYPE_COLLECTABLE, Z_TYPE_FLAGS_SHIFT, IS_STRING_EX, IS_ARRAY_EX, IS_OBJECT_EX, IS_RESOURCE_EX, IS_REFERENCE_EX, IS_INTERNED_STRING_EX);
  return 0;
}
